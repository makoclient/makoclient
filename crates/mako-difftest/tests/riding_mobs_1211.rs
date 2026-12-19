//! Riding mobs in 1.21.11 against the real client: saddled horses, donkeys, mules and camels
//! (keys, the charged jump and its packets, the camel's dash), pigs with a carrot on a stick
//! and striders with a warped fungus on a stick (always forward, the look turns them, the boost
//! from the server's entity data, the strider on lava). Traces come from `tools/oracle-1211`
//! (see docs/17-minecraft-1-21-11.md).

use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_physics_v774::{
    Aabb, BlockKind, BlockPhysics, CollisionWorld, Input, JumpCharge, Mount, MountKind, MountStats,
    MovePacket, PLAYER_RIDING_OFFSET, Player, SentState, TickOutput, movement_flags, rider_keys,
};
use mako_protocol::Packet;
use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::play::serverbound::MovePlayerPosRot;
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SETS: &[&str] = &[
    "1.21.11-ride-mobs",
    "1.21.11-ride-mobs-more",
    "1.21.11-ride-camel",
    "1.21.11-ride-water",
    "1.21.11-ride-water-more",
    "1.21.11-ride-flow",
];

fn dir(kind: &str, set: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(set)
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

fn f64_at(v: &Value, key: &str) -> Result<f64> {
    Ok(f64::from_bits(hex64(&v[key])?))
}

fn f32_at(v: &Value, key: &str) -> Result<f32> {
    Ok(f32::from_bits(hex32(&v[key])?))
}

fn physics_of(state: &str) -> Result<BlockPhysics> {
    let name = state.split('[').next().unwrap_or(state);
    let short = name
        .strip_prefix("minecraft:")
        .ok_or("state needs minecraft:")?;
    let kind = |kind| BlockPhysics {
        kind,
        ..BlockPhysics::AIR
    };
    Ok(match short {
        "air" => BlockPhysics::AIR,
        "stone" => BlockPhysics::SOLID,
        "water" => kind(BlockKind::Water),
        "lava" => kind(BlockKind::Lava),
        "rail" => kind(BlockKind::Passable),
        "obsidian" => BlockPhysics::SOLID,
        "ice" => BlockPhysics {
            kind: BlockKind::Ice,
            friction: 0.98,
            ..BlockPhysics::SOLID
        },
        other => return Err(format!("unsupported block state {other}").into()),
    })
}

struct GridWorld {
    blocks: HashMap<(i32, i32, i32), BlockPhysics>,
    /// The `level` of water blocks that are not sources.
    levels: HashMap<(i32, i32, i32), u8>,
}

impl GridWorld {
    fn from_scenario(scenario: &Value) -> Result<Self> {
        let mut blocks = HashMap::new();
        let mut levels = HashMap::new();
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let list = b[key].as_array().ok_or("corner")?;
                Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let state = b["state"].as_str().ok_or("state")?;
            let physics = physics_of(state)?;
            let level = state
                .split("level=")
                .nth(1)
                .and_then(|rest| rest.trim_end_matches(']').parse::<u8>().ok());
            for x in from[0].min(to[0])..=from[0].max(to[0]) {
                for y in from[1].min(to[1])..=from[1].max(to[1]) {
                    for z in from[2].min(to[2])..=from[2].max(to[2]) {
                        blocks.insert((x, y, z), physics);
                        match level {
                            Some(level) if physics.kind == BlockKind::Water => {
                                levels.insert((x, y, z), level);
                            }
                            _ => {
                                levels.remove(&(x, y, z));
                            }
                        }
                    }
                }
            }
        }
        Ok(Self { blocks, levels })
    }
}

impl CollisionWorld for GridWorld {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.blocks
            .get(&(x, y, z))
            .copied()
            .unwrap_or(BlockPhysics::AIR)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        mako_physics_v774::collision::push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        (-8..=8).contains(&chunk_x) && (-8..=8).contains(&chunk_z)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> mako_physics_v774::FluidState {
        use mako_physics_v774::FluidState;
        if self.block_physics(x, y, z).kind != BlockKind::Water {
            return FluidState::NONE;
        }
        self.levels
            .get(&(x, y, z))
            .map_or(FluidState::SOURCE, |level| FluidState::from_level(*level))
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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn move_string(packet: &MovePacket) -> String {
    match packet {
        MovePacket::Pos(p) => format!(
            "position {:x} {:x} {:x} {}",
            p.x.to_bits(),
            p.y.to_bits(),
            p.z.to_bits(),
            p.flags
        ),
        MovePacket::PosRot(p) => format!(
            "position_look {:x} {:x} {:x} {:x} {:x} {}",
            p.x.to_bits(),
            p.y.to_bits(),
            p.z.to_bits(),
            p.yaw.to_bits(),
            p.pitch.to_bits(),
            p.flags
        ),
        MovePacket::Rot(p) => format!(
            "look {:x} {:x} {}",
            p.yaw.to_bits(),
            p.pitch.to_bits(),
            p.flags
        ),
        MovePacket::StatusOnly(p) => format!("ground {}", p.flags),
    }
}

/// The trace's serverbound packets as strings; the tick end is left out.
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
        let b64 = |key: &str| -> Result<String> { Ok(format!("{:x}", hex64(&p[key])?)) };
        let b32 = |key: &str| -> Result<String> { Ok(format!("{:x}", hex32(&p[key])?)) };
        match kind {
            "input" => list.push(format!("input {}", int(&p["bits"])?)),
            "position" => list.push(format!(
                "position {} {} {} {}",
                b64("x")?,
                b64("y")?,
                b64("z")?,
                flags()?
            )),
            "position_look" => list.push(format!(
                "position_look {} {} {} {} {} {}",
                b64("x")?,
                b64("y")?,
                b64("z")?,
                b32("yaw")?,
                b32("pitch")?,
                flags()?
            )),
            "look" => list.push(format!(
                "look {} {} {}",
                b32("yaw")?,
                b32("pitch")?,
                flags()?
            )),
            "ground" => list.push(format!("ground {}", flags()?)),
            "paddle" | "steer" => {
                list.push(format!("{kind} {}", p["wire"].as_str().ok_or("wire")?))
            }
            "action" => list.push(match p.get("jump") {
                Some(power) => format!(
                    "action {} {}",
                    p["action"].as_str().ok_or("action")?,
                    int(power)?
                ),
                None => format!("action {}", p["action"].as_str().ok_or("action")?),
            }),
            // Item use and hotbar packets belong to the use and inventory sets.
            "use" | "swing" | "held_item" | "use_item" => {}
            "other" => match p["class"].as_str().ok_or("class")? {
                "ServerboundClientTickEndPacket" => {}
                "ServerboundAcceptTeleportationPacket" => list.push("accept_teleport".into()),
                other => list.push(other.to_string()),
            },
            other => list.push(other.to_string()),
        }
    }
    Ok(list)
}

/// A teleport the server sent before this tick: the position the client answered with.
fn teleport_in(expected: &Value) -> Result<Option<([f64; 3], f32, f32)>> {
    let packets = expected["packets"].as_array().ok_or("packets")?;
    let accepted = packets
        .iter()
        .position(|p| p["class"].as_str() == Some("ServerboundAcceptTeleportationPacket"));
    let Some(at) = accepted else {
        return Ok(None);
    };
    let answer = packets.get(at + 1).ok_or("teleport without an answer")?;
    Ok(Some((
        [
            f64_at(answer, "x")?,
            f64_at(answer, "y")?,
            f64_at(answer, "z")?,
        ],
        f32_at(answer, "yaw")?,
        f32_at(answer, "pitch")?,
    )))
}

fn walk_packets(out: &TickOutput, list: &mut Vec<String>) {
    if let Some(input) = out.input_packet {
        list.push(format!("input {}", input.inputs));
    }
    if let Some(packet) = &out.move_packet {
        list.push(move_string(packet));
    }
}

fn build_player(initial: &Value) -> Result<Player> {
    let mut player = Player::new(
        f64_at(initial, "x")?,
        f64_at(initial, "y")?,
        f64_at(initial, "z")?,
        f32_at(initial, "yaw")?,
        f32_at(initial, "pitch")?,
    );
    player.velocity = [
        f64_at(initial, "motion_x")?,
        f64_at(initial, "motion_y")?,
        f64_at(initial, "motion_z")?,
    ];
    player.on_ground = initial["on_ground"].as_bool().ok_or("on_ground")?;
    let last = &initial["last_sent"];
    player.sent = SentState {
        position: [f64_at(last, "x")?, f64_at(last, "y")?, f64_at(last, "z")?],
        yaw: f32_at(last, "yaw")?,
        pitch: f32_at(last, "pitch")?,
        on_ground: last["on_ground"].as_bool().ok_or("on_ground")?,
        horizontal_collision: last["horizontal_collision"].as_bool().unwrap_or(false),
        ticks_since_position: int(&last["ticks_since_position"])?,
        inputs: Some(u8::try_from(int(&last["input"])?)?),
    };
    Ok(player)
}

/// The mob the server seats the player on in a scenario: entity type, feet and yaw.
fn server_mount(scenario: &Value) -> Result<Option<(String, [f64; 3], f32)>> {
    for event in scenario["events"].as_array().into_iter().flatten() {
        let m = &event["server_mount"];
        if m.is_object() {
            return Ok(Some((
                m["name"].as_str().ok_or("name")?.to_string(),
                [num(&m["x"])?, num(&m["y"])?, num(&m["z"])?],
                m.get("yaw").map(num).transpose()?.unwrap_or(0.0) as f32,
            )));
        }
    }
    Ok(None)
}

fn compare_within(what: &str, ours: f64, theirs: f64, slack: f64, diffs: &mut Vec<String>) {
    if slack == 0.0 {
        compare(what, ours.to_bits(), theirs.to_bits(), diffs);
    } else if (ours - theirs).abs() > slack {
        diffs.push(format!("{what}: ours {ours:e} vs vanilla {theirs:e}"));
    }
}

fn compare(what: &str, ours: u64, theirs: u64, diffs: &mut Vec<String>) {
    let both_zero = ours << 1 == 0 && theirs << 1 == 0;
    if ours != theirs && !both_zero {
        diffs.push(format!(
            "{what}: ours {:e} vs vanilla {:e}",
            f64::from_bits(ours),
            f64::from_bits(theirs)
        ));
    }
}

fn stats_of(v: &Value) -> Result<MountStats> {
    Ok(MountStats {
        speed: f64_at(v, "movement_speed")?,
        jump_strength: v
            .get("jump_strength")
            .map(|_| f64_at(v, "jump_strength"))
            .transpose()?
            .unwrap_or(0.0),
        step_height: f64_at(v, "step_height")?,
    })
}

fn mount_from_trace(v: &Value, yaw: f32, pitch: f32) -> Result<(Mount, String)> {
    let name = v["type"].as_str().ok_or("vehicle type")?.to_string();
    let kind = MountKind::of(&name).ok_or_else(|| format!("{name} is not a mount"))?;
    let size = mako_world_v774::sizes::entity_size(&name).ok_or("entity size")?;
    let mut mount = Mount::new(
        kind,
        [f64_at(v, "x")?, f64_at(v, "y")?, f64_at(v, "z")?],
        [
            f64_at(v, "motion_x")?,
            f64_at(v, "motion_y")?,
            f64_at(v, "motion_z")?,
        ],
        yaw,
        pitch,
        (size.width, size.height),
        stats_of(v)?,
    );
    mount.on_ground = v["on_ground"].as_bool().ok_or("on_ground")?;
    Ok((mount, name))
}

/// The boost of a pig or strider is only fitted to 1e-6 (see the checklist row's gap).
fn compare_mount(mount: &Mount, v: &Value, slack: f64, diffs: &mut Vec<String>) -> Result {
    for (i, axis) in ["x", "y", "z"].iter().enumerate() {
        compare_within(
            &format!("vehicle {axis}"),
            mount.position[i],
            f64::from_bits(hex64(&v[*axis])?),
            slack,
            diffs,
        );
        let key = format!("motion_{axis}");
        compare_within(
            &format!("vehicle {key}"),
            mount.velocity[i],
            f64::from_bits(hex64(&v[key.as_str()])?),
            slack,
            diffs,
        );
    }
    for (what, ours) in [("yaw", mount.yaw), ("pitch", mount.pitch)] {
        if ours.to_bits() != hex32(&v[what])? {
            diffs.push(format!(
                "vehicle {what}: ours {ours} vs vanilla {}",
                f32_at(v, what)?
            ));
        }
    }
    if mount.on_ground != v["on_ground"].as_bool().ok_or("on_ground")? {
        diffs.push(format!("vehicle on_ground: ours {}", mount.on_ground));
    }
    Ok(())
}

/// The server's entity data on the mount (index to value text), as the trace has it.
fn data_of(v: &Value, index: &str) -> Option<String> {
    v.get("data")?.get(index)?.as_str().map(str::to_string)
}

/// The hotbar item the rider holds on a tick, from the scenario's hotbar and slot changes.
fn held_items(scenario: &Value) -> Vec<Option<String>> {
    let mut hotbar: Vec<Option<String>> = vec![None; 9];
    for h in scenario["hotbar"].as_array().into_iter().flatten() {
        if let (Some(slot), Some(item)) = (h["slot"].as_u64(), h["item"].as_str()) {
            hotbar[(slot as usize).min(8)] = Some(item.to_string());
        }
    }
    let mut selected = scenario["selected"].as_u64().unwrap_or(0) as usize;
    let mut held = Vec::new();
    for step in scenario["steps"].as_array().into_iter().flatten() {
        if let Some(slot) = step["slot"].as_u64() {
            selected = slot as usize;
        }
        let ticks = step["ticks"].as_u64().unwrap_or(0);
        for _ in 0..ticks {
            held.push(hotbar[selected.min(8)].clone());
        }
    }
    held
}

fn replay(path: &Path, set: &str) -> Result<Vec<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let trace_path = dir("traces", set).join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(
        &fs::read_to_string(&trace_path)
            .map_err(|e| format!("missing trace {} ({e})", trace_path.display()))?,
    )?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let world = GridWorld::from_scenario(&scenario)?;
    let mut player = build_player(initial)?;
    let held = held_items(&scenario);
    let mut yaw = f32::from_bits(hex32(&initial["yaw"])?);
    let mut pitch = f32::from_bits(hex32(&initial["pitch"])?);
    let mut mount: Option<(Mount, String)> = match initial.get("vehicle") {
        Some(v) => Some(mount_from_trace(v, yaw, pitch)?),
        None => None,
    };
    let server_spawn = server_mount(&scenario)?;
    // A strider that starts cold (on land) is slower from its first tick.
    if let (Some((m, _)), Some(v)) = (mount.as_mut(), initial.get("vehicle"))
        && data_of(v, "18").as_deref() == Some("true")
    {
        m.set_cold(true);
    }
    let saddled = scenario["mount"]["saddled"].as_bool().unwrap_or(true)
        && scenario["mount"]["name"].as_str() != Some("minecraft:never");
    let mut charge = JumpCharge::default();
    let mut controlled = false;
    let mut since_jump = usize::MAX / 2;
    let mut last_vehicle: Option<Value> = initial.get("vehicle").cloned();
    let mut last_boost = initial.get("vehicle").and_then(|v| data_of(v, "17"));
    let mut last_cold = initial.get("vehicle").and_then(|v| data_of(v, "18"));
    let mut expected = recorded.iter();
    let mut tick = 0usize;
    for step in steps(&scenario)? {
        for _ in 0..step.ticks {
            let want = expected
                .next()
                .ok_or_else(|| format!("{name}: trace has fewer ticks than the scenario"))?;
            let mut ours = Vec::new();
            let mut diffs = Vec::new();
            if let Some(y) = step.yaw {
                yaw = y;
            }
            if let Some(p) = step.pitch {
                pitch = p;
            }
            player.yaw = yaw;
            player.pitch = pitch;
            // The server's teleport that puts the player on the mob it just spawned.
            if let Some((position, to_yaw, to_pitch)) = teleport_in(want)? {
                player.apply_sync_position(&SyncPosition {
                    teleport_id: 0,
                    position,
                    motion: [0.0; 3],
                    yaw: to_yaw,
                    pitch: to_pitch,
                    relative: 0,
                });
                ours.push("accept_teleport".to_string());
                ours.push(move_string(&MovePacket::PosRot(MovePlayerPosRot {
                    x: position[0],
                    y: position[1],
                    z: position[2],
                    yaw: to_yaw,
                    pitch: to_pitch,
                    flags: movement_flags(false, false),
                })));
                yaw = to_yaw;
                pitch = to_pitch;
                player.yaw = yaw;
                player.pitch = pitch;
            }
            if mount.is_some() && want.get("vehicle").is_none() {
                // The server took the player off: the boat sets cover getting off.
                return Ok(Vec::new());
            }
            let Some(v) = want.get("vehicle") else {
                // Before the server seats the player, it walks.
                let out = player.tick(step.input, &world);
                walk_packets(&out, &mut ours);
                let theirs = java_packets(want)?;
                if ours != theirs {
                    diffs.push(format!("packets: ours {ours:?} vs vanilla {theirs:?}"));
                }
                if let Some(first) = diffs.first() {
                    return Ok(vec![format!("{name} tick {tick}: {first}")]);
                }
                tick += 1;
                continue;
            };
            // The server seats the player on a mob it spawned: the mob appears this tick.
            if mount.is_none() {
                let (kind, feet, spawn_yaw) = server_spawn
                    .clone()
                    .ok_or("a vehicle appeared without server_mount")?;
                let (mut spawned, kind_name) = mount_from_trace(v, spawn_yaw, 0.0)?;
                spawned.position = feet;
                spawned.velocity = [0.0; 3];
                spawned.on_ground = false;
                debug_assert_eq!(kind, kind_name);
                mount = Some((spawned, kind_name));
            }
            let (m, kind_name) = mount.as_mut().ok_or("mount")?;
            // The mob follows the rider when it is saddled and, for the item-steered ones, the
            // rider holds the item.
            let now = held.get(tick).cloned().flatten();
            let wants_item = m.kind.steering_item();
            let steered = saddled
                && wants_item.is_none_or(|item| now.as_deref() == Some(item))
                && !scenario_unsaddled(&scenario);
            let was_controlled = controlled;
            controlled = steered;
            if controlled
                && !was_controlled
                && tick > 0
                && let Some(old) = &last_vehicle
            {
                let (fresh, _) = mount_from_trace(old, yaw, pitch)?;
                *m = fresh;
            }
            if let Some(total) = data_of(v, "17")
                && Some(&total) != last_boost.as_ref()
            {
                m.boost(total.parse::<i32>()?);
                last_boost = Some(total);
            }
            if let Some(cold) = data_of(v, "18")
                && Some(&cold) != last_cold.as_ref()
            {
                m.set_cold(cold == "true");
                last_cold = Some(cold);
            }
            if controlled {
                m.tick(&world, yaw, pitch);
            }
            let seat_kind = m.kind;
            let (attachment, forward_offset) = seat_kind.seat(kind_name);
            let rad = m.yaw.to_radians();
            let feet = if controlled {
                m.position
            } else {
                [f64_at(v, "x")?, f64_at(v, "y")?, f64_at(v, "z")?]
            };
            let seat = [
                feet[0] - f64::from(rad.sin()) * forward_offset,
                feet[1] + attachment - PLAYER_RIDING_OFFSET,
                feet[2] + f64::from(rad.cos()) * forward_offset,
            ];
            // The mob says whether it can jump (a camel resting from its dash, a saddle that
            // has not reached the client yet).
            let can_jump = m.can_jump() && v.get("canJump").and_then(Value::as_bool) != Some(false);
            let jump_before = charge.tick(step.input.jump, can_jump);
            if let Some(scale) = want.get("jump_scale")
                && m.kind.jumps()
                && charge.scale().to_bits() != hex32(scale)?
            {
                diffs.push(format!(
                    "jump bar: ours {} vs vanilla {}",
                    charge.scale(),
                    f32::from_bits(hex32(scale)?)
                ));
            }
            let out = player.ride(step.input, seat, false, &world);
            let mut jump_sent = None;
            if controlled
                && m.kind.jumps()
                && let Some(power) = jump_before
            {
                m.rider_jumped(power);
                jump_sent = Some(power);
            }
            since_jump += 1;
            if let Some(power) = jump_sent {
                since_jump = 0;
                ours.push(format!("action START_RIDING_JUMP {power}"));
            }
            if let Some(input) = out.input_packet {
                ours.push(format!("input {}", input.inputs));
            }
            ours.push(move_string(&MovePacket::Rot(out.look)));
            if controlled {
                ours.push(format!(
                    "steer {}",
                    hex(&m.move_packet().encode_body_vec()?)
                ));
                m.set_keys(rider_keys(step.input));
                compare_mount(
                    m,
                    v,
                    if name.contains("boost") { 1.0e-6 } else { 0.0 },
                    &mut diffs,
                )?;
            }
            // The rider's own box walks from where it sat; only its height and flags are
            // compared (the sideways rearing of a jumping horse is not drawn here).
            // A strider's rider bobs with its walk and a horse's rears up after a jump; both
            // are only drawn.
            if seat_kind != MountKind::Strider && since_jump > 60 {
                compare(
                    "y",
                    player.position[1].to_bits(),
                    hex64(&want["y"])?,
                    &mut diffs,
                );
            }
            let mut theirs = java_packets(want)?;
            // The chunk batch answer and a refreshed inventory are not riding.
            theirs.retain(|p| {
                p != "ServerboundChunkBatchReceivedPacket" && p != "recv_container_set_content"
            });
            if name.contains("boost") {
                // The mob's state is compared above with the boost's slack.
                ours.retain(|p| !p.starts_with("steer"));
                theirs.retain(|p| !p.starts_with("steer"));
            }
            if ours != theirs {
                diffs.push(format!("packets: ours {ours:?} vs vanilla {theirs:?}"));
            }
            last_vehicle = Some(v.clone());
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

fn scenario_unsaddled(scenario: &Value) -> bool {
    scenario["mount"]["saddled"].as_bool() == Some(false)
}

trait EncodeBody {
    fn encode_body_vec(&self) -> Result<Vec<u8>>;
}

impl<P: Packet> EncodeBody for P {
    fn encode_body_vec(&self) -> Result<Vec<u8>> {
        let mut body = Vec::new();
        self.encode_body(&mut body)?;
        Ok(body)
    }
}

fn scenario_paths(set: &str) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir("scenarios", set))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
    paths.sort();
    Ok(paths)
}

#[test]
fn mob_riding_scenarios_are_well_formed() -> Result {
    for set in SETS {
        let paths = scenario_paths(set)?;
        assert!(paths.len() > 1);
        for path in paths {
            let scenario: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
            let name = scenario["name"].as_str().ok_or("name")?;
            let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("stem")?;
            assert!(stem.ends_with(name), "{stem} must end with its name {name}");
            GridWorld::from_scenario(&scenario)?;
            steps(&scenario)?;
            if let Some(mount) = scenario.get("mount") {
                let kind = mount["name"].as_str().ok_or("mount name")?;
                assert!(MountKind::of(kind).is_some(), "{kind} is not a mount");
            }
        }
    }
    Ok(())
}

#[test]
fn mob_riding_matches_vanilla_1_21_11_tick_for_tick() -> Result {
    let mut failures = Vec::new();
    let mut count = 0;
    for set in SETS {
        for path in scenario_paths(set)? {
            if path.file_stem().is_some_and(|s| s == "00_warmup") {
                continue;
            }
            count += 1;
            failures.extend(replay(&path, set).map_err(|e| format!("{}: {e}", path.display()))?);
        }
    }
    assert!(count > 0, "no behavior scenarios");
    assert!(
        failures.is_empty(),
        "first mismatch per scenario:\n{}",
        failures.join("\n")
    );
    Ok(())
}
