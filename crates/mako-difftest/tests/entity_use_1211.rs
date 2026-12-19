use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_physics_v774::{
    BlockPhysics, CollisionWorld, EntityUse, EntityUseState, Input, InteractionPacket, Interactor,
    MAIN_HAND, MovePacket, OFF_HAND, PickTarget, Player, Pose, SentState, entity_hit_point,
    movement_flags, pick_entity, raycast_pick_block, view_vector,
};
use mako_protocol::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    EntityAttribute, SetPassengers, SpawnEntity, UpdateAttributes,
};
use mako_protocol::v774::entities::serverbound::Interact;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::SetEquipment;
use mako_world_v774::EntityStore;
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const TRACE_HINT: &str = "record it with tools/oracle-1211 (see docs/17-minecraft-1-21-11.md)";
const SET: &str = "1.21.11-entity-use";
// Measured in a vanilla 1.21.11 Update Attributes body for a scale=0.5 server
// zombie: entity 3, one attribute, id 25, base 0.5, no modifiers.
const SCALE_ATTRIBUTE_ID: i32 = 25;

fn dir(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(SET)
}

fn int(v: &Value) -> Result<i32> {
    Ok(i32::try_from(v.as_i64().ok_or("expected integer")?)?)
}

fn num(v: &Value) -> Result<f64> {
    v.as_f64().ok_or_else(|| "expected number".into())
}

fn boolean(v: &Value) -> Result<bool> {
    v.as_bool().ok_or_else(|| "expected boolean".into())
}

fn hex64(v: &Value) -> Result<u64> {
    Ok(u64::from_str_radix(v.as_str().ok_or("expected hex")?, 16)?)
}

fn hex32(v: &Value) -> Result<u32> {
    Ok(u32::from_str_radix(v.as_str().ok_or("expected hex")?, 16)?)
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
            let state = b["state"].as_str().ok_or("state")?;
            let physics = match state {
                "minecraft:stone" => BlockPhysics::SOLID,
                "minecraft:air" => BlockPhysics::AIR,
                other => return Err(format!("unsupported block state {other}").into()),
            };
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
    use_click: bool,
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
                use_click: keys.contains('V') || keys.contains('U'),
            })
        })
        .collect()
}

#[derive(Clone)]
struct Target {
    id: i32,
    name: String,
}

fn non_empty_slot() -> Slot {
    Slot {
        count: 1,
        item_id: 1,
        added: Vec::new(),
        removed: Vec::new(),
    }
}

fn decoded<P: Packet>(packet: &P) -> Result<P> {
    Ok(P::decode(&packet.encode()?)?)
}

impl Target {
    /// Adds the target through the same packet decode/store/read path the client uses.
    /// The numeric metadata and equipment indexes are test input from the 1.21.11
    /// protocol table; production has to decode, store and read those network values.
    fn add_json(e: &Value, id: i32, entities: &mut EntityStore) -> Result<Self> {
        let name = match e["type"].as_str().ok_or("entity type")? {
            "player" => "minecraft:player",
            _ => e["name"].as_str().ok_or("entity name")?,
        };
        let position = [num(&e["x"])?, num(&e["y"])?, num(&e["z"])?];
        let facing = int(&e.get("facing").cloned().unwrap_or((-1).into()))?;
        let baby = e.get("baby").map(boolean).transpose()?.unwrap_or(false);
        let scale = e.get("scale").map(num).transpose()?;
        let saddled = e.get("saddled").map(boolean).transpose()?.unwrap_or(false);
        let harnessed = e
            .get("harnessed")
            .map(boolean)
            .transpose()?
            .unwrap_or(false);
        let tamed = e.get("tamed").map(boolean).transpose()?.unwrap_or(false);
        let frame_filled = e.get("item").is_some_and(|item| !item.is_null());
        let occupied = e
            .get("passenger")
            .is_some_and(|passenger| !passenger.is_null());

        entities.spawn(&decoded(&SpawnEntity {
            entity_id: id,
            uuid: 0,
            kind: 0,
            position,
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        })?);

        let mut metadata = Vec::new();
        if baby {
            // The independent metadata layout from the 1.21.11 protocol table: armor
            // stands use byte flags at 15, piglins use index 17, other ageable/zombie
            // babies use index 16. The replay writes these directly so the production
            // reader cannot accidentally satisfy itself through a shared scenario flag.
            let short = name.strip_prefix("minecraft:").unwrap_or(name);
            let (index, value) = if short == "armor_stand" {
                (15, EntityDataValue::Byte(0x01))
            } else if short == "piglin" {
                (17, EntityDataValue::Boolean(true))
            } else {
                (16, EntityDataValue::Boolean(true))
            };
            metadata.push(EntityDataEntry { index, value });
        }
        if facing >= 0 {
            metadata.push(EntityDataEntry {
                index: 8,
                value: EntityDataValue::Direction(facing),
            });
        }
        if frame_filled {
            metadata.push(EntityDataEntry {
                index: 9,
                value: EntityDataValue::ItemStack(Box::new(non_empty_slot())),
            });
        }
        if tamed {
            metadata.push(EntityDataEntry {
                index: 17,
                value: EntityDataValue::Byte(0x02),
            });
        }
        if !metadata.is_empty()
            && !entities.apply_metadata(&decoded(&SetEntityData {
                entity_id: id,
                entries: metadata,
            })?)
        {
            return Err(format!("metadata packet missed entity {id}").into());
        }

        let mut equipment = Vec::new();
        if harnessed {
            equipment.push((6, non_empty_slot()));
        }
        if saddled {
            equipment.push((7, non_empty_slot()));
        }
        if !equipment.is_empty()
            && !entities.apply_equipment(&decoded(&SetEquipment {
                entity_id: id,
                slots: equipment,
            })?)
        {
            return Err(format!("equipment packet missed entity {id}").into());
        }
        if let Some(scale) = scale
            && !entities.update_attributes(&decoded(&UpdateAttributes {
                entity_id: id,
                attributes: vec![EntityAttribute {
                    id: SCALE_ATTRIBUTE_ID,
                    base: scale,
                    modifiers: Vec::new(),
                }],
            })?)
        {
            return Err(format!("attribute packet missed entity {id}").into());
        }
        if occupied
            && !entities.set_passengers(&decoded(&SetPassengers {
                entity_id: id,
                passengers: vec![id + 100],
            })?)
        {
            return Err(format!("passenger packet missed entity {id}").into());
        }
        Ok(Self {
            id,
            name: name.to_string(),
        })
    }

    fn add_scenario(scenario: &Value, entities: &mut EntityStore) -> Result<Vec<Self>> {
        let mut targets = Vec::new();
        for e in scenario["entities"].as_array().ok_or("entities")? {
            let id = 1000 + targets.len() as i32;
            targets.push(Self::add_json(e, id, entities)?);
        }
        if let Some(events) = scenario["events"].as_array() {
            for event in events {
                if int(&event["tick"])? == 0 && event.get("server_mob").is_some() {
                    let id = 1000 + targets.len() as i32;
                    targets.push(Self::add_json(&event["server_mob"], id, entities)?);
                }
            }
        }
        Ok(targets)
    }

    fn pick_target(&self, entities: &EntityStore) -> Result<PickTarget> {
        let entity = entities
            .get(self.id)
            .ok_or_else(|| format!("missing stored entity {}", self.id))?;
        PickTarget::from_entity(&self.name, entity, Some(SCALE_ATTRIBUTE_ID))
            .ok_or_else(|| format!("no size for {}", self.name).into())
    }
}

struct EntityUseReplay {
    interactor: Interactor,
    entities: EntityStore,
    targets: Vec<Target>,
    wire: bool,
    hotbar: HashMap<i16, String>,
    offhand: Option<String>,
    sent: Vec<String>,
}

impl EntityUseReplay {
    fn from_scenario(scenario: &Value) -> Result<Self> {
        let mut hotbar = HashMap::new();
        for stack in scenario["hotbar"].as_array().into_iter().flatten() {
            hotbar.insert(
                int(&stack["slot"])? as i16,
                stack["item"].as_str().ok_or("item")?.to_string(),
            );
        }
        let selected = scenario.get("selected").map(int).transpose()?.unwrap_or(0) as i16;
        let mut interactor = Interactor::new();
        let _ = interactor.select_slot(selected);
        let mut entities = EntityStore::new();
        let targets = Target::add_scenario(scenario, &mut entities)?;
        Ok(Self {
            interactor,
            entities,
            targets,
            wire: scenario["wire"].as_bool().unwrap_or(false),
            hotbar,
            offhand: scenario["offhand"]["item"].as_str().map(str::to_string),
            sent: Vec::new(),
        })
    }

    fn held_item(&self, hand: i32) -> Option<&String> {
        if hand == MAIN_HAND {
            self.hotbar.get(&self.interactor.selected_slot())
        } else {
            self.offhand.as_ref()
        }
    }

    fn use_click(&mut self, player: &Player, world: &GridWorld, sneaking: bool) -> Result {
        let eye = [
            player.position[0],
            player.position[1] + f64::from(player.eye_height()),
            player.position[2],
        ];
        let look = view_vector(player.yaw, player.pitch);
        let block = raycast_pick_block(world, eye, look, player.attributes.block_interaction_range);
        let block_distance = block.as_ref().map(|hit| {
            let d = [
                hit.hit[0] - eye[0],
                hit.hit[1] - eye[1],
                hit.hit[2] - eye[2],
            ];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        });
        let picks = self
            .targets
            .iter()
            .map(|target| target.pick_target(&self.entities))
            .collect::<Result<Vec<_>>>()?;
        let Some(hit) = pick_entity(
            eye,
            look,
            player.attributes.entity_interaction_range,
            block_distance,
            picks,
        ) else {
            return Ok(());
        };
        let target = self
            .targets
            .iter()
            .find(|target| target.id == hit.id)
            .ok_or("picked unknown target")?;
        let entity = self
            .entities
            .get(target.id)
            .ok_or("picked entity missing from the store")?;
        let target_name = target.name.clone();
        let target_position = entity.position;
        let target_state = EntityUseState::from_entity(&target_name, entity, sneaking, false);
        let length = block_distance.unwrap_or(
            player
                .attributes
                .block_interaction_range
                .max(player.attributes.entity_interaction_range),
        );
        let point = entity_hit_point(eye, look, length, &hit.bounds);
        let location = [
            (point[0] - target_position[0]) as f32,
            (point[1] - target_position[1]) as f32,
            (point[2] - target_position[2]) as f32,
        ];
        for hand in [MAIN_HAND, OFF_HAND] {
            let item = self.held_item(hand).cloned();
            let kind = EntityUse::of_state(
                &target_name,
                EntityUseState {
                    held_item: item.is_some(),
                    item: item.as_deref().and_then(mako_physics_v774::entity_use_item),
                    ..target_state
                },
            );
            let (packets, consumed) = self
                .interactor
                .use_on_entity(hand, target.id, location, sneaking, kind);
            for packet in packets {
                match packet {
                    InteractionPacket::Attack(packet) => {
                        self.sent.push(interact_string(&packet, self.wire)?);
                    }
                    InteractionPacket::Swing(packet) => {
                        let hand = if packet.hand == MAIN_HAND {
                            "MAIN_HAND"
                        } else {
                            "OFF_HAND"
                        };
                        self.sent.push(format!("swing {hand}"));
                    }
                    _ => {}
                }
            }
            if consumed {
                return Ok(());
            }
            // The scenarios use apple at full hunger: it sends Use Item after a Pass, but
            // cannot start eating. No scenario here needs a held use to suppress the off hand.
            if item.is_some() {
                self.sent.push("use".to_string());
            }
        }
        Ok(())
    }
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

fn rust_packets(out: &mako_physics_v774::TickOutput) -> Vec<String> {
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

/// A packet body in hex without its leading VarInt (the entity id, which differs between
/// the oracle and the harness).
fn skip_var_int(hex: &str) -> Result<&str> {
    let mut at = 0;
    loop {
        let byte = u8::from_str_radix(hex.get(at..at + 2).ok_or("short wire")?, 16)?;
        at += 2;
        if byte & 0x80 == 0 {
            return Ok(&hex[at..]);
        }
    }
}

fn interact_string(packet: &Interact, wire: bool) -> Result<String> {
    if !wire {
        return Ok(format!("use_entity {}", packet.sneaking));
    }
    let mut body = Vec::new();
    packet.encode_body(&mut body)?;
    let hex: String = body.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "use_entity {} {}",
        packet.sneaking,
        skip_var_int(&hex)?
    ))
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
            "use_entity" => {
                let sneak = p["sneak"].as_bool().ok_or("sneak")?;
                match p["wire"].as_str() {
                    Some(wire) => list.push(format!("use_entity {sneak} {}", skip_var_int(wire)?)),
                    None => list.push(format!("use_entity {sneak}")),
                }
            }
            "swing" => list.push(format!("swing {}", p["hand"].as_str().ok_or("swing hand")?)),
            "use" => list.push("use".to_string()),
            _ => {}
        }
    }
    Ok(list)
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

fn compare_tick(
    player: &Player,
    out: &mako_physics_v774::TickOutput,
    input: Input,
    replay: &EntityUseReplay,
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
    for (what, ours, key) in [
        ("yaw", player.yaw.to_bits(), "yaw"),
        ("pitch", player.pitch.to_bits(), "pitch"),
        ("eye_height", player.eye_height().to_bits(), "eye_height"),
    ] {
        let theirs = hex32(&expected[key])?;
        if ours != theirs {
            diffs.push(format!("{what}: ours {ours:x} vs vanilla {theirs:x}"));
        }
    }
    for (what, ours, key) in [
        ("on_ground", player.on_ground, "on_ground"),
        ("sprinting", player.sprinting, "sprinting"),
        (
            "collided_horizontally",
            player.horizontal_collision,
            "collided_horizontally",
        ),
    ] {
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
    let mut ours = replay.sent.clone();
    ours.extend(rust_packets(out));
    let theirs = java_packets(expected)?;
    if ours != theirs {
        diffs.push(format!("packets: ours {ours:?} vs vanilla {theirs:?}"));
    }
    Ok(diffs)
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
    let mut replay = EntityUseReplay::from_scenario(&scenario)?;
    let mut expected = recorded.iter();
    let mut tick = 0usize;
    for step in steps(&scenario)? {
        for n in 0..step.ticks {
            let want = expected
                .next()
                .ok_or_else(|| format!("{name}: trace has fewer ticks than the scenario"))?;
            replay.sent.clear();
            if n == 0 && step.use_click {
                replay.use_click(&player, &world, step.input.shift)?;
            }
            let out = player.tick(step.input, &world);
            let diffs = compare_tick(&player, &out, step.input, &replay, want)?;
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
    if paths.is_empty() {
        return Err(format!("no scenarios in {}", dir("scenarios").display()).into());
    }
    Ok(paths)
}

#[test]
fn entity_use_matches_vanilla_1_21_11_tick_for_tick() -> Result {
    let mut failures = Vec::new();
    for path in scenario_paths()? {
        failures.extend(replay(&path).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    assert!(
        failures.is_empty(),
        "first mismatch per scenario:\n{}",
        failures.join("\n")
    );
    Ok(())
}
