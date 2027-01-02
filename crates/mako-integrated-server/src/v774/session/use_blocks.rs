//! A use click on a work station, door, trapdoor, fence gate, button or lever.

use mako_physics_v774::Direction;
use mako_protocol::v774::entities::serverbound::UseItemOn;
use mako_protocol::v774::play::BlockPos;
use mako_world_v774::block_sounds::use_event;

use super::{Output, Session, SessionError};
use crate::v774::mob_sounds::SOUND_CATEGORY_BLOCKS;
use crate::v774::mobs::named_sound_payload;
use crate::v774::stations::station;
use crate::v774::world::ServerWorld;

const CRAFTING_TABLE: &str = "crafting_table";
const STONE_BUTTON_TICKS: u64 = 20;
const WOODEN_BUTTON_TICKS: u64 = 30;
const HINGE_PITCH: f32 = 0.9;
const LEVER_VOLUME: f32 = 0.3;
const LEVER_ON_PITCH: f32 = 0.6;
const LEVER_OFF_PITCH: f32 = 0.5;
const FACINGS: [&str; 4] = ["south", "west", "north", "east"];

struct Click {
    changes: Vec<(BlockPos, u32)>,
    event: String,
    volume: f32,
    pitch: f32,
    client_plays_it: bool,
    pressed: Option<u64>,
}

pub(super) fn looks_to(yaw: f32) -> &'static str {
    let quarter = (f64::from(yaw) / 90.0 + 0.5).floor() as i64;
    FACINGS[quarter.rem_euclid(4) as usize]
}

pub(super) fn opposite(facing: &str) -> &'static str {
    match facing {
        "south" => "north",
        "west" => "east",
        "north" => "south",
        _ => "west",
    }
}

fn button_ticks(name: &str) -> u64 {
    if matches!(name, "stone_button" | "polished_blackstone_button") {
        STONE_BUTTON_TICKS
    } else {
        WOODEN_BUTTON_TICKS
    }
}

impl Session {
    pub(super) fn use_block(
        &mut self,
        pos: BlockPos,
        state: u32,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<bool, SessionError> {
        let name = self.config.blocks.short_name(state).unwrap_or_default();
        let station = station(name);
        if station.is_some() || name == CRAFTING_TABLE {
            self.open_table(pos, station, out)?;
            return Ok(true);
        }
        let pitch = HINGE_PITCH + 0.1 * self.rng.unit() as f32;
        let Some(click) = self.clicked_block(pos, state, world, pitch) else {
            return Ok(false);
        };
        if let Some(ticks) = click.pressed {
            out.pressed = Some((pos, ticks));
        }
        if click.changes.is_empty() {
            return Ok(true);
        }
        for (at, state) in click.changes {
            self.change_block(at, state, world, out)?;
        }
        let sound = self.block_sound(&click.event, pos, click.volume, click.pitch);
        if click.client_plays_it {
            out.others.extend(sound);
        } else {
            out.broadcast.extend(sound);
        }
        Ok(true)
    }

    /// What the real server tells who clicked after every click, whatever it did.
    pub(super) fn tell_clicked(
        &self,
        action: &UseItemOn,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let pos = action.location;
        self.resend_block(pos, world, out)?;
        let Some(face) = Direction::from_id(action.direction) else {
            return Ok(());
        };
        let (dx, dy, dz) = face.offset();
        let beside = BlockPos {
            x: pos.x + dx,
            y: pos.y + dy,
            z: pos.z + dz,
        };
        self.resend_block(beside, world, out)
    }

    /// A sound in the middle of the block at `pos`.
    pub(super) fn block_sound(
        &mut self,
        event: &str,
        pos: BlockPos,
        volume: f32,
        pitch: f32,
    ) -> Option<Vec<u8>> {
        let middle = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
        let seed = self.rng.seed();
        named_sound_payload(event, SOUND_CATEGORY_BLOCKS, middle, volume, pitch, seed)
    }

    fn clicked_block(
        &self,
        pos: BlockPos,
        state: u32,
        world: &mut ServerWorld,
        hinge_pitch: f32,
    ) -> Option<Click> {
        let blocks = &self.config.blocks;
        let name = blocks.short_name(state)?;
        let is = |key: &str| blocks.property(state, key) == Some("true");
        let flipped = |value: bool| if value { "false" } else { "true" };
        if name == "lever" {
            let on = is("powered");
            return Some(Click {
                changes: vec![(pos, blocks.with_property(state, "powered", flipped(on))?)],
                event: "block.lever.click".into(),
                volume: LEVER_VOLUME,
                pitch: if on { LEVER_OFF_PITCH } else { LEVER_ON_PITCH },
                client_plays_it: false,
                pressed: None,
            });
        }
        if name.ends_with("_button") {
            let changes = if is("powered") {
                Vec::new()
            } else {
                vec![(pos, blocks.with_property(state, "powered", "true")?)]
            };
            return Some(Click {
                changes,
                event: use_event(name, "button", false),
                volume: 1.0,
                pitch: 1.0,
                client_plays_it: true,
                pressed: Some(button_ticks(name)),
            });
        }
        if name.starts_with("iron_") {
            return None;
        }
        let part = ["_trapdoor", "_door", "_fence_gate"]
            .into_iter()
            .find(|end| name.ends_with(end))?
            .trim_start_matches('_');
        let open = is("open");
        let mut changed = blocks.with_property(state, "open", flipped(open))?;
        if part == "fence_gate" && !open {
            let looks = looks_to(self.yaw);
            if blocks.property(state, "facing") == Some(opposite(looks)) {
                changed = blocks.with_property(changed, "facing", looks)?;
            }
        }
        let mut changes = vec![(pos, changed)];
        if part == "door" {
            let step = if blocks.property(state, "half") == Some("lower") {
                1
            } else {
                -1
            };
            let other = BlockPos {
                y: pos.y + step,
                ..pos
            };
            if let Some(half) = world.block(other.x, other.y, other.z)
                && blocks.short_name(half) == Some(name)
                && let Some(half) = blocks.with_property(half, "open", flipped(open))
            {
                changes.push((other, half));
            }
        }
        Some(Click {
            changes,
            event: use_event(name, part, open),
            volume: 1.0,
            pitch: hinge_pitch,
            client_plays_it: true,
            pressed: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_world_v774::{BlockRegistry, Dimension};

    use super::super::ServerConfig;
    use super::*;
    use crate::v774::world::FlatBlocks;

    const BLOCKS: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:oak_door": {"states": [
            {"id": 10, "default": true, "properties": {"half": "lower", "open": "false"}},
            {"id": 11, "properties": {"half": "upper", "open": "false"}},
            {"id": 12, "properties": {"half": "lower", "open": "true"}},
            {"id": 13, "properties": {"half": "upper", "open": "true"}}]},
        "minecraft:iron_door": {"states": [
            {"id": 20, "default": true, "properties": {"half": "lower", "open": "false"}}]},
        "minecraft:oak_fence_gate": {"states": [
            {"id": 30, "default": true, "properties": {"facing": "north", "open": "false"}},
            {"id": 31, "properties": {"facing": "south", "open": "true"}},
            {"id": 32, "properties": {"facing": "north", "open": "true"}},
            {"id": 33, "properties": {"facing": "south", "open": "false"}}]},
        "minecraft:lever": {"states": [
            {"id": 40, "default": true, "properties": {"powered": "false"}},
            {"id": 41, "properties": {"powered": "true"}}]},
        "minecraft:oak_button": {"states": [
            {"id": 50, "default": true, "properties": {"powered": "false"}},
            {"id": 51, "properties": {"powered": "true"}}]}
    }"#;

    fn setup() -> (Session, ServerWorld) {
        let session = Session::new(ServerConfig {
            blocks: Arc::new(BlockRegistry::from_blocks_report(BLOCKS).unwrap()),
            ..Default::default()
        });
        let world = ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default());
        (session, world)
    }

    fn click(session: &mut Session, world: &mut ServerWorld, y: i32) -> (bool, Output) {
        let mut out = Output::default();
        let state = world.block(1, y, 1).unwrap();
        let pos = BlockPos { x: 1, y, z: 1 };
        let took = session.use_block(pos, state, world, &mut out).unwrap();
        (took, out)
    }

    #[test]
    fn a_door_opens_and_shuts_with_both_halves() {
        let (mut session, mut world) = setup();
        world.set_block(1, -60, 1, 10);
        world.set_block(1, -59, 1, 11);
        let (took, out) = click(&mut session, &mut world, -59);
        assert!(took && out.others.len() == 1);
        assert_eq!(world.block(1, -60, 1), Some(12));
        assert_eq!(world.block(1, -59, 1), Some(13));
        click(&mut session, &mut world, -60);
        assert_eq!(world.block(1, -60, 1), Some(10));
        assert_eq!(world.block(1, -59, 1), Some(11));
        world.set_block(1, -60, 1, 20);
        assert!(!click(&mut session, &mut world, -60).0);
    }

    #[test]
    fn a_gate_opens_away_from_who_opens_it() {
        let (mut session, mut world) = setup();
        world.set_block(1, -60, 1, 30);
        session.yaw = 0.0;
        click(&mut session, &mut world, -60);
        assert_eq!(world.block(1, -60, 1), Some(31));
    }

    #[test]
    fn a_lever_flips_and_a_button_asks_for_its_release() {
        let (mut session, mut world) = setup();
        world.set_block(1, -60, 1, 40);
        click(&mut session, &mut world, -60);
        assert_eq!(world.block(1, -60, 1), Some(41));
        click(&mut session, &mut world, -60);
        assert_eq!(world.block(1, -60, 1), Some(40));
        world.set_block(1, -60, 1, 50);
        let (_, out) = click(&mut session, &mut world, -60);
        assert_eq!(world.block(1, -60, 1), Some(51));
        assert_eq!(out.pressed, Some((BlockPos { x: 1, y: -60, z: 1 }, 30)));
        assert!(click(&mut session, &mut world, -60).1.others.is_empty());
    }
}
