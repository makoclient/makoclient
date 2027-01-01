//! What a tool in the hand does to the block it is used on, as the real server answers
//! (`1.21.11-tools-on-blocks`, run 53168905284).

use mako_physics_v774::{BlockClick, Direction, click, click_changes};
use mako_protocol::v774::entities::serverbound::UseItemOn;
use mako_protocol::v774::hud::clientbound as hud_cb;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::slot::Slot;

use super::use_blocks::{looks_to, opposite};
use super::{MAIN_HAND, Output, PlayerMode, Session, SessionError};
use crate::v774::items::{BLOCK_PICKUP_DELAY, ItemDrop};
use crate::v774::world::ServerWorld;

const OFF_HAND: i32 = 1;
const EVENT_WAX_ON: i32 = 3003;
const EVENT_WAX_OFF: i32 = 3004;
const EVENT_SCRAPE: i32 = 3005;
const EVENT_DOUSED: i32 = 1009;
const PUMPKIN_SEEDS: i32 = 4;
const SIDES: [(Direction, &str); 4] = [
    (Direction::North, "north"),
    (Direction::South, "south"),
    (Direction::West, "west"),
    (Direction::East, "east"),
];

/// A block after the click and where it is.
type Cell = (u32, [i32; 3]);

/// What a tool made of a block.
struct Worked {
    cells: Vec<Cell>,
    sound: Option<&'static str>,
    event: Option<i32>,
    roots: bool,
}

impl Worked {
    fn heard(cells: Vec<Cell>, sound: &'static str) -> Self {
        Self {
            cells,
            sound: Some(sound),
            event: None,
            roots: false,
        }
    }
}

impl Session {
    /// A use click with a tool or a honeycomb. Returns whether it did something.
    pub(super) fn use_tool(
        &mut self,
        action: &UseItemOn,
        state: u32,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<bool, SessionError> {
        if self.mode == PlayerMode::Adventure {
            return Ok(false);
        }
        let Some(item) = self.hand_item_name(action.hand) else {
            return Ok(false);
        };
        let item = item.strip_prefix("minecraft:").unwrap_or(&item);
        let Some(worked) = self.worked(action, state, item, world) else {
            return Ok(false);
        };
        let pos = action.location;
        let doused = worked.event == Some(EVENT_DOUSED);
        // A double chest shows the event on both halves, a door on the clicked one.
        let door = self.config.blocks.property(state, "half").is_some();
        let shown = if door { 1 } else { worked.cells.len() };
        self.change_cells(&worked.cells, world, out)?;
        if let Some(sound) = worked.sound {
            out.others.extend(self.block_sound(sound, pos, 1.0, 1.0));
        }
        for &(_, [x, y, z]) in &worked.cells[..shown] {
            let Some(event) = worked.event else {
                break;
            };
            let event = hud_cb::LevelEvent {
                event,
                location: BlockPos { x, y, z },
                data: 0,
                global: false,
            };
            if doused {
                out.send_all(&event)?;
            } else {
                out.send_others(&event)?;
            }
        }
        if worked.roots
            && let Some(face) = Direction::from_id(action.direction)
        {
            self.pop_roots(pos, face, out);
        }
        if item == "honeycomb" {
            self.spend_held(action.hand, out)?;
        } else {
            self.wear_tool(action.hand, out)?;
        }
        Ok(true)
    }

    fn worked(
        &self,
        action: &UseItemOn,
        state: u32,
        item: &str,
        world: &mut ServerWorld,
    ) -> Option<Worked> {
        let blocks = &self.config.blocks;
        let name = blocks.short_name(state)?;
        // The block answers itself, which is not the item's turn.
        if !self.sneaking
            && click(blocks, state, Some("stick")).is_some()
            && !name.ends_with("copper_golem_statue")
        {
            return None;
        }
        let pos = action.location;
        let at = [pos.x, pos.y, pos.z];
        let block = |name: &str| {
            let state = blocks.default_state(&format!("minecraft:{name}"))?;
            Some(vec![(state, at)])
        };
        let hoe = item.ends_with("_hoe");
        if hoe && name == "rooted_dirt" {
            return Some(Worked {
                roots: true,
                ..Worked::heard(block("dirt")?, "item.hoe.till")
            });
        }
        if hoe || item.ends_with("_shovel") {
            if action.direction == Direction::Down.id() {
                return None;
            }
            if !hoe && matches!(name, "campfire" | "soul_campfire") {
                let lit = blocks.property(state, "lit") == Some("true");
                let out = blocks.with_property(state, "lit", "false")?;
                return lit.then(|| Worked {
                    cells: vec![(out, at)],
                    sound: None,
                    event: Some(EVENT_DOUSED),
                    roots: false,
                });
            }
            let (becomes, sound) = match (hoe, name) {
                (true, "grass_block" | "dirt" | "dirt_path") => ("farmland", "item.hoe.till"),
                (true, "coarse_dirt") => ("dirt", "item.hoe.till"),
                (
                    false,
                    "grass_block" | "dirt" | "coarse_dirt" | "rooted_dirt" | "podzol" | "mycelium",
                ) => ("dirt_path", "item.shovel.flatten"),
                _ => return None,
            };
            let above = world.block(pos.x, pos.y + 1, pos.z)?;
            return blocks
                .is_air(above)
                .then(|| block(becomes))
                .flatten()
                .map(|cells| Worked::heard(cells, sound));
        }
        let axe = item.ends_with("_axe");
        if !axe && !matches!(item, "honeycomb" | "shears") {
            return None;
        }
        // The shield in the other hand is raised instead.
        if axe
            && action.hand == MAIN_HAND
            && !self.sneaking
            && self.hand_item_name(OFF_HAND).as_deref() == Some("minecraft:shield")
        {
            return None;
        }
        let changes = click_changes(
            blocks,
            |[x, y, z]| world.block(x, y, z),
            at,
            BlockClick {
                item: Some(item),
                yaw: self.yaw,
                height: f64::from(action.cursor[1]),
                hungry: false,
                item_only: true,
            },
        );
        if changes.cells.is_empty() {
            return None;
        }
        let (sound, event) = match item {
            "honeycomb" => (None, Some(EVENT_WAX_ON)),
            "shears" => (Some("block.growing_plant.crop"), None),
            _ if name.starts_with("waxed_") => (Some("item.axe.wax_off"), Some(EVENT_WAX_OFF)),
            _ if ["exposed_", "weathered_", "oxidized_"]
                .iter()
                .any(|stage| name.starts_with(stage)) =>
            {
                (Some("item.axe.scrape"), Some(EVENT_SCRAPE))
            }
            _ => (Some("item.axe.strip"), None),
        };
        Some(Worked {
            cells: changes.cells,
            sound,
            event,
            roots: false,
        })
    }

    /// Shears carve a pumpkin. That is an answer of the block: it comes in Adventure Mode too, and
    /// not for who sneaks.
    pub(super) fn carve(
        &mut self,
        action: &UseItemOn,
        state: u32,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<bool, SessionError> {
        let blocks = &self.config.blocks;
        if blocks.short_name(state) != Some("pumpkin")
            || self.hand_item_name(action.hand).as_deref() != Some("minecraft:shears")
        {
            return Ok(false);
        }
        let Some(face) = Direction::from_id(action.direction) else {
            return Ok(false);
        };
        // Carved from above or below it looks at the player.
        let ahead = opposite(looks_to(self.yaw));
        let side = SIDES.iter().find(|(side, _)| *side == face);
        let Some(&(side, facing)) = side.or_else(|| SIDES.iter().find(|(_, name)| *name == ahead))
        else {
            return Ok(false);
        };
        let (dx, _, dz) = side.offset();
        let (dx, dz) = (f64::from(dx), f64::from(dz));
        let Some(carved) = blocks
            .default_state("minecraft:carved_pumpkin")
            .and_then(|carved| blocks.with_property(carved, "facing", facing))
        else {
            return Ok(false);
        };
        let pos = action.location;
        self.change_block(pos, carved, world, out)?;
        out.broadcast
            .extend(self.block_sound("block.pumpkin.carve", pos, 1.0, 1.0));
        if let Some(stack) = self.stack_named("minecraft:pumpkin_seeds", PUMPKIN_SEEDS) {
            out.drops.push(ItemDrop {
                stack,
                position: [
                    f64::from(pos.x) + 0.5 + 0.65 * dx,
                    f64::from(pos.y) + 0.1,
                    f64::from(pos.z) + 0.5 + 0.65 * dz,
                ],
                velocity: [
                    0.05 * dx + 0.02 * self.rng.unit(),
                    0.05,
                    0.05 * dz + 0.02 * self.rng.unit(),
                ],
                pickup_delay: 0,
            });
        }
        self.wear_tool(action.hand, out)?;
        Ok(true)
    }

    /// Roots jump out of the side of the block that was clicked.
    fn pop_roots(&mut self, pos: BlockPos, face: Direction, out: &mut Output) {
        let Some(stack) = self.stack_named("minecraft:hanging_roots", 1) else {
            return;
        };
        let (dx, dy, dz) = face.offset();
        let rng = &mut self.rng;
        let mut aside = |side: i32| match side {
            0 => (0.5 + rng.spread(0.25), rng.spread(0.1)),
            side => (0.5 + 0.625 * f64::from(side), 0.1 * f64::from(side)),
        };
        let (x, speed_x) = aside(dx);
        let (z, speed_z) = aside(dz);
        let (y, speed_y) = match dy {
            1 => (1.0, 0.2),
            0 => (0.375 + rng.spread(0.25), 0.1 * rng.unit()),
            _ => (-0.25, 0.0),
        };
        out.drops.push(ItemDrop {
            stack,
            position: [
                f64::from(pos.x) + x,
                f64::from(pos.y) + y,
                f64::from(pos.z) + z,
            ],
            velocity: [speed_x, speed_y, speed_z],
            pickup_delay: BLOCK_PICKUP_DELAY,
        });
    }

    /// Changes both halves of a door or a double chest together: a half that stands alone for a
    /// moment would become a single one.
    fn change_cells(
        &mut self,
        cells: &[Cell],
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        for &(state, [x, y, z]) in cells.iter().skip(1) {
            world.set_block(x, y, z, state);
        }
        for &(state, [x, y, z]) in cells {
            self.change_block(BlockPos { x, y, z }, state, world, out)?;
        }
        Ok(())
    }

    /// One use of the tool in `hand`. Every tool that works on a block wears here.
    pub(super) fn wear_tool(&mut self, hand: i32, out: &mut Output) -> Result<(), SessionError> {
        let [main, off] = self.held_ids();
        let id = if hand == MAIN_HAND { main } else { off };
        let item = u16::try_from(id).ok();
        let item = item.and_then(|id| self.config.items.item(id));
        match item.map(|item| item.max_damage) {
            Some(durability) if durability > 0 => self.wear_held(hand, durability, out),
            _ => Ok(()),
        }
    }

    pub(super) fn stack_named(&self, name: &str, count: i32) -> Option<Slot> {
        Some(Slot {
            count,
            item_id: i32::from(self.config.items.index(name)?),
            added: Vec::new(),
            removed: Vec::new(),
        })
    }
}
