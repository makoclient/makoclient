//! Light while blocks are placed and broken by hand, and while a furnace turns on and off: our own
//! server and our client against the real 1.21.11 game (`scenarios/1.21.11-hand-light`, oracle run
//! 53166245395). The recording holds the sky and block light the real client had in a box after every
//! step, and every Update Light packet the real server sent for the 25 chunks round it.
//!
//! The clicks of the scenario go through our client's player and our server's own packets go back
//! into the client's world, in the order of `v774_game`: packets, tick, predicted blocks, light.
//! Our flat world has its floor 64 blocks lower than the scenario.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mako_client_v774::v774_player::{Key, LocalPlayer, Outgoing};
use mako_integrated_server::GameMode;
use mako_integrated_server::v774::{
    ChestStore, FlatBlocks, LocalConnection, LocalServer, SavedContainerV774, SavedStoveV774,
    ServerConfig, item_blocks,
};
use mako_physics_v774::{Input, InteractionPacket, Player, WorldCollider};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::chunk::ChunkData;
use mako_protocol::v774::configuration::{clientbound as cfg_cb, serverbound as cfg_sb};
use mako_protocol::v774::entities::clientbound::AcknowledgeBlockChange;
use mako_protocol::v774::hud::clientbound::PlayerRotation;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::play::{BlockPos, clientbound as play_cb, serverbound as play_sb};
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_world_v774::{BlockRegistry, BlockState, Dimension, ItemRegistry, World};
use serde_json::{Value, json};

mod game_blocks;

const WAIT: Duration = Duration::from_secs(20);
const LOWER: i32 = 64;
const FURNACE: BlockPos = BlockPos {
    x: 12,
    y: 4 - LOWER,
    z: 12,
};
/// The floor block that is dug. Its sky light is not compared: the recorded server had sent this
/// section without sky light, as it was empty then, and the real client left the hole at 0. Ours
/// sends sky light for every section, and there a dug hole gets 15 (`relight_1211.rs`, step `dug`).
const HOLE: [i32; 3] = [6, 3, 8];
/// How long the fire of the recorded furnace burned (ticks 192 to 292).
const FIRE_TICKS: i32 = 100;

fn read(kind: &str) -> Value {
    let root = env!("CARGO_MANIFEST_DIR");
    let path = format!("{root}/{kind}/1.21.11-hand-light/hand_light.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn runs(text: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    for run in text.as_str().unwrap().split(',') {
        let (value, count) = run.split_once('*').unwrap();
        let count = count.parse().unwrap();
        out.extend(std::iter::repeat_n(value.parse::<u8>().unwrap(), count));
    }
    out
}

fn items() -> ItemRegistry {
    let block = |name: &str| {
        json!({"components": {
            "minecraft:max_stack_size": 64,
            "minecraft:item_name": {"translate": format!("block.minecraft.{name}")},
        }})
    };
    let report = json!({
        "minecraft:air": {"components": {}},
        "minecraft:torch": block("torch"),
        "minecraft:stone": block("stone"),
    });
    ItemRegistry::from_items_report(report.to_string().as_bytes()).unwrap()
}

/// When the client works out light between the packets of one answer.
#[derive(Clone, Copy, Debug)]
enum Frames {
    /// Every packet comes in a frame of its own.
    Each,
    /// They all come in one frame.
    Together,
}

struct Game {
    server: LocalServer,
    chests: Arc<Mutex<ChestStore>>,
    connection: LocalConnection,
    blocks: Arc<BlockRegistry>,
    items: Arc<ItemRegistry>,
    world: World,
    player: LocalPlayer,
    frames: Frames,
    light_updates: Vec<String>,
}

impl Game {
    fn join(frames: Frames) -> Self {
        let blocks = Arc::new(game_blocks::game().unwrap().registry);
        let items = Arc::new(items());
        let config = ServerConfig {
            game_mode: GameMode::Creative,
            view_distance: 3,
            item_blocks: item_blocks(&items, &blocks),
            items: items.clone(),
            blocks: blocks.clone(),
            ..ServerConfig::default()
        };
        let chests = config.chests.clone();
        let server = LocalServer::spawn(config, FlatBlocks::from_registry(&blocks)).unwrap();
        let connection = server.connect().unwrap();
        let mut world = World::new(Dimension::OVERWORLD);
        world.track_light_changes();

        let mut player = LocalPlayer::new();
        player.set_report_data(&items, Default::default(), Default::default());
        player.join(1, 1, false);
        let mut body = Player::new(8.5, f64::from(4 - LOWER), 8.5, 0.0, 0.0);
        body.on_ground = true;
        body.abilities.instabuild = true;
        player.replace_physics(body);

        let mut game = Self {
            server,
            chests,
            connection,
            blocks,
            items,
            world,
            player,
            frames,
            light_updates: Vec::new(),
        };
        game.log_in();
        game
    }

    fn send(&self, packet: &impl Packet) {
        self.connection.send(packet.encode().unwrap()).unwrap();
    }

    fn log_in(&mut self) {
        self.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        self.send(&LoginStart {
            name: "Lamp".into(),
            uuid: 42,
        });
        LoginSuccess::decode(&self.connection.recv_timeout(WAIT).unwrap()).unwrap();
        self.send(&LoginAcknowledged);
        loop {
            let payload = self.connection.recv_timeout(WAIT).unwrap();
            match packet_id(&payload).unwrap() {
                cfg_cb::KnownPacks::ID => {
                    self.send(&cfg_sb::ClientInformation::default());
                    self.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::FinishConfiguration::ID => break,
                _ => {}
            }
        }
        self.send(&cfg_sb::AcknowledgeFinishConfiguration);
        loop {
            let payload = self.connection.recv_timeout(WAIT).unwrap();
            match packet_id(&payload).unwrap() {
                play_cb::SyncPosition::ID => {
                    let sync = play_cb::SyncPosition::decode(&payload).unwrap();
                    self.send(&play_sb::ConfirmTeleport {
                        teleport_id: sync.teleport_id,
                    });
                }
                play_cb::ChunkBatchFinished::ID => break,
                _ => self.receive(&payload),
            }
        }
        self.send(&play_sb::ChunkBatchReceived {
            chunks_per_tick: 10.0,
        });
        self.send(&play_sb::PlayerLoaded);
        for x in 1..=8 {
            self.send(&play_sb::MovePlayerPos {
                x: f64::from(x) + 0.5,
                y: f64::from(4 - LOWER),
                z: f64::from(x) + 0.5,
                flags: 1,
            });
        }
        for (slot, name) in ["minecraft:torch", "minecraft:stone"].iter().enumerate() {
            let item = Slot {
                count: 8,
                item_id: i32::from(self.items.index(name).unwrap()),
                ..Slot::empty()
            };
            self.world.inventory.player_slots[36 + slot] = item.clone();
            self.send(&SetCreativeModeSlot {
                slot: 36 + slot as i16,
                item,
            });
        }
        self.answer();
    }

    /// What `v774_game` does with these packets.
    fn receive(&mut self, payload: &[u8]) {
        match packet_id(payload).unwrap() {
            ChunkData::ID => {
                let chunk = ChunkData::decode(payload).unwrap();
                self.world.load_chunk(&chunk).unwrap();
            }
            play_cb::BlockUpdate::ID => {
                let update = play_cb::BlockUpdate::decode(payload).unwrap();
                let at = [update.location.x, update.location.y, update.location.z];
                let state = update.block_state as BlockState;
                if !self.player.hold_block_update(at, state) {
                    self.world.apply_block_update(&update).unwrap();
                }
            }
            play_cb::SectionBlocksUpdate::ID => {
                let update = play_cb::SectionBlocksUpdate::decode(payload).unwrap();
                self.player.apply_section_update(&mut self.world, &update);
            }
            play_cb::UpdateLight::ID => {
                let update = play_cb::UpdateLight::decode(payload).unwrap();
                let light = &update.light;
                self.light_updates.push(format!(
                    "chunk {} {}: block light of sections {:x?}, none in {:x?}",
                    update.chunk_x, update.chunk_z, light.block_mask, light.empty_block_mask
                ));
                self.world.apply_light_update(&update).unwrap();
            }
            AcknowledgeBlockChange::ID => {
                let ack = AcknowledgeBlockChange::decode(payload).unwrap();
                self.player
                    .acknowledge_block_changes(&mut self.world, ack.sequence);
            }
            _ => return,
        }
        if matches!(self.frames, Frames::Each) {
            self.world.relight(&mut Vec::new());
        }
    }

    /// Takes everything the server has said by now: it answers one message after the other, so
    /// after the answer to this question those before it have theirs.
    fn answer(&mut self) {
        self.server.block(0, 0, 0).unwrap();
        while let Some(payload) = self.connection.try_recv().unwrap() {
            self.receive(&payload);
        }
        self.world.relight(&mut Vec::new());
    }

    fn set_block(&mut self, at: [i32; 3], name: &str) {
        let [x, y, z] = at;
        let y = y - LOWER;
        let state = self.blocks.default_state(name).unwrap();
        self.server.set_block(BlockPos { x, y, z }, state).unwrap();
        self.answer();
        assert_eq!(self.world.block(x, y, z), Some(state));
    }

    fn step(&mut self, step: &Value) {
        let angle = |key: &str, now: f32| step[key].as_f64().map_or(now, |angle| angle as f32);
        self.player.apply_rotation(&PlayerRotation {
            yaw: angle("yaw", self.player.yaw()),
            relative_yaw: false,
            pitch: angle("pitch", self.player.pitch()),
            relative_pitch: false,
        });
        if let Some(slot) = step["slot"].as_i64() {
            self.player.select_slot(slot as i16);
        }
        let key = match step["keys"].as_str().unwrap() {
            "" => None,
            "V" => Some(Key::Use),
            "C" => Some(Key::Attack),
            other => panic!("unknown keys {other}"),
        };
        // The pauses only give the real game time; a few ticks are enough for ours.
        for tick in 0..step["ticks"].as_u64().unwrap().min(8) {
            if tick == 0 {
                match key {
                    Some(Key::Use) => {
                        self.player.press(Key::Use);
                        self.player.release_use();
                    }
                    Some(key) => {
                        self.player.press(key);
                        self.player.release_attack();
                    }
                    None => {}
                }
            }
            let mut out = Vec::new();
            let collider = WorldCollider::new(&self.world, &self.blocks);
            self.player
                .advance(0.05, Input::default(), &collider, &mut out);
            let predicted = self.player.commit_predicted_placements(&mut self.world);
            assert_eq!(
                predicted.len(),
                usize::from(tick == 0 && key.is_some()),
                "the client shows its own click at once: {step}"
            );
            self.world.relight(&mut Vec::new());
            for packet in &out {
                match packet {
                    Outgoing::Interact(InteractionPacket::UseItemOn(packet)) => self.send(packet),
                    Outgoing::Interact(InteractionPacket::Action(packet)) => self.send(packet),
                    Outgoing::Interact(InteractionPacket::HeldSlot(packet)) => self.send(packet),
                    _ => {}
                }
            }
            self.answer();
            for [x, y, z] in predicted {
                let server = self.server.block(x, y, z).unwrap();
                assert_eq!(self.world.block(x, y, z), server, "the server agrees");
            }
        }
    }

    fn burn(&mut self) {
        let position = [FURNACE.x, FURNACE.y, FURNACE.z];
        let fire = SavedContainerV774 {
            position,
            items: Vec::new(),
            furnace: Some(SavedStoveV774 {
                lit_left: FIRE_TICKS,
                lit_total: FIRE_TICKS,
                cook: 0,
                cook_total: 0,
                experience_hundredths: 0,
            }),
        };
        *self.chests.lock().unwrap() = ChestStore::restore(&[fire], &self.items);
    }

    fn wait_for_furnace(&mut self, lit: &str) {
        let [x, y, z] = [FURNACE.x, FURNACE.y, FURNACE.z];
        let deadline = Instant::now() + WAIT;
        loop {
            self.answer();
            let state = self.world.block(x, y, z).unwrap();
            if self.blocks.property(state, "lit") == Some(lit) {
                return;
            }
            assert!(Instant::now() < deadline, "the furnace never got lit={lit}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The cells of the recorded box whose light is not the real one.
    fn wrong(&self, bounds: [i32; 6], step: &Value) -> Vec<String> {
        let (sky, block) = (runs(&step["sky"]), runs(&step["block"]));
        let [x0, y0, z0, x1, y1, z1] = bounds;
        let mut real = sky.into_iter().zip(block);
        let mut wrong = Vec::new();
        for y in y0..=y1 {
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let (sky, block) = real.next().unwrap();
                    let at = y - LOWER;
                    let ours = (
                        self.world.sky_light(x, at, z).unwrap(),
                        self.world.block_light(x, at, z).unwrap(),
                    );
                    let sky_counts = [x, y, z] != HOLE;
                    if ours.1 != block || sky_counts && ours.0 != sky {
                        wrong.push(format!(
                            "{x} {y} {z}: real sky {sky} block {block}, ours sky {} block {}",
                            ours.0, ours.1
                        ));
                    }
                }
            }
        }
        assert!(real.next().is_none());
        wrong
    }
}

/// Plays the scenario: the cells that came out wrong after each recorded step, and the Update Light
/// packets our server sent on the way.
fn play(frames: Frames) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let (scenario, trace) = (read("scenarios"), read("traces"));
    let bounds: [i32; 6] = serde_json::from_value(trace["box"].clone()).unwrap();
    let mut recorded = trace["steps"].as_array().unwrap().iter();
    let mut game = Game::join(frames);
    game.set_block([12, 4, 8], "minecraft:torch");
    game.set_block([-3, 4, 8], "minecraft:torch");
    game.set_block([12, 4, 12], "minecraft:furnace");
    let mut steps = Vec::new();
    for step in scenario["steps"].as_array().unwrap() {
        match step["screenshot"].as_str() {
            Some("furnace_on") => {
                game.burn();
                game.wait_for_furnace("true");
            }
            Some("furnace_off") => game.wait_for_furnace("false"),
            _ => game.step(step),
        }
        if let Some(name) = step["screenshot"].as_str() {
            let real = recorded.next().unwrap();
            assert_eq!(real["name"], name);
            steps.push((name.to_string(), game.wrong(bounds, real)));
        }
    }
    assert!(recorded.next().is_none());
    let Game {
        server,
        light_updates,
        ..
    } = game;
    server.shutdown().unwrap();
    (steps, light_updates)
}

fn light_stays(frames: Frames) {
    let (steps, _) = play(frames);
    assert_eq!(steps.len(), 8);
    assert!(
        steps[0].1.is_empty(),
        "before the first click: {:?}",
        steps[0].1
    );
    let wrong: Vec<String> = steps
        .iter()
        .filter(|(_, wrong)| !wrong.is_empty())
        .map(|(name, wrong)| format!("{name}: {} cells, such as {}", wrong.len(), wrong[0]))
        .collect();
    assert!(wrong.is_empty(), "{frames:?}:\n{}", wrong.join("\n"));
}

#[test]
fn torches_stay_lit_while_blocks_change_by_hand_one_packet_a_frame() {
    light_stays(Frames::Each);
}

#[test]
fn torches_stay_lit_while_blocks_change_by_hand_all_packets_in_a_frame() {
    light_stays(Frames::Together);
}

#[test]
fn no_light_is_sent_for_a_changed_block() {
    let trace = read("traces");
    assert_eq!(trace["chunks_watched"], 25);
    let real = trace["light_updates"].as_array().unwrap();
    let (_, ours) = play(Frames::Each);
    assert_eq!(ours.len(), real.len(), "ours: {ours:#?}");
}
