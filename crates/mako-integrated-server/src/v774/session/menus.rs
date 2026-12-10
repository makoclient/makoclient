//! Opening, clicking, closing and watching the container menus of a session:
//! the crafting table, chests and furnaces, plus what happens to the block
//! entities when their block is broken.

use mako_protocol::v774::entities::clientbound::CloseContainer as ClosedContainer;
use mako_protocol::v774::slot::clientbound::ContainerSetData;

use super::*;

const CHEST_TITLE: &str = "Chest";
const FURNACE_TITLE: &str = "Furnace";
const CHEST_VIEWERS_EVENT: u8 = 1;

impl Session {
    pub(super) fn send_menu(&mut self, out: &mut Output) -> Result<(), SessionError> {
        out.send(&ContainerSetContent {
            container_id: self.crafting.container_id(),
            state_id: self.crafting.state_id(&self.inventory),
            items: self.crafting.contents(&self.inventory),
            carried_item: self.inventory.cursor.clone(),
        })
    }

    /// Copies what the block holds into the open menu before a click.
    /// Returns false when the block is gone.
    fn load_block_slots(&mut self, world: &ServerWorld) -> bool {
        let Some((_, pos)) = self.crafting.open_block() else {
            return true;
        };
        let Some(entity) = world.entities.get(pos) else {
            return false;
        };
        match self.crafting.open_slots_mut() {
            Some(slots) => {
                *slots = entity.slots().to_vec();
                true
            }
            None => false,
        }
    }

    fn store_block_slots(&mut self, world: &mut ServerWorld) {
        let Some((_, pos)) = self.crafting.open_block() else {
            return;
        };
        if let (Some(entity), Some(slots)) =
            (world.entities.get_mut(pos), self.crafting.open_slots())
        {
            *entity.slots_mut() = slots.clone();
        }
    }

    pub(super) fn click_container(
        &mut self,
        click: &ContainerClick,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if click.container_id != self.crafting.container_id() {
            return Ok(());
        }
        if !self.load_block_slots(world) {
            return self.sync_menu(world, out);
        }
        if click.state_id != self.crafting.state_id(&self.inventory) {
            return self.send_menu(out);
        }
        let changed = self.crafting.click(
            &mut self.inventory,
            &self.config.recipes,
            &self.config.items,
            click.slot,
            click.button,
            click.mode,
        );
        if changed.is_empty() {
            return Ok(());
        }
        self.store_block_slots(world);
        self.crafting.mark_shown();
        let state_id = self.crafting.bump_state_id(&mut self.inventory);
        for slot in changed {
            out.send(&ContainerSetSlot {
                container_id: self.crafting.container_id(),
                state_id,
                slot: slot as i16,
                item: self.crafting.slot(&self.inventory, slot),
            })?;
        }
        out.send(&SetCursorItem {
            item: self.inventory.cursor.clone(),
        })
    }

    pub(super) fn close_container(
        &mut self,
        close: &CloseContainer,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if close.container_id != self.crafting.container_id() {
            return Ok(());
        }
        self.close_menu(world, out)?;
        self.send_inventory(out)
    }

    /// Closes the open menu: the crafting grid and the cursor stack go back
    /// to the inventory and a chest shuts its lid.
    pub(super) fn close_menu(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let block = self.crafting.open_block();
        let rest = self.crafting.close(&mut self.inventory, &self.config.items);
        self.throw_all(rest, out);
        match block {
            Some((Kind::Chest, pos)) => self.chest_lid(pos, false, world, out),
            _ => Ok(()),
        }
    }

    fn chest_lid(
        &mut self,
        pos: BlockPos,
        open: bool,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let block_id = world
            .block(pos.x, pos.y, pos.z)
            .and_then(|state| self.config.blocks.block_protocol_id(state));
        let Some(block_id) = block_id else {
            return Ok(());
        };
        out.send_all(&hud_cb::BlockEvent {
            location: pos,
            b0: CHEST_VIEWERS_EVENT,
            b1: u8::from(open),
            block_id,
        })
    }

    pub(super) fn open_crafting_table(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        self.cancel_eating(out)?;
        self.close_menu(world, out)?;
        let container_id = self.crafting.open_table();
        out.send(&OpenScreen {
            container_id,
            kind: MENU_CRAFTING,
            title: Nbt::String(CRAFTING_TITLE.into()),
        })?;
        self.send_menu(out)
    }

    fn open_block_menu(
        &mut self,
        kind: Kind,
        pos: BlockPos,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let (name, menu, title) = match kind {
            Kind::Chest => (CHEST, MENU_GENERIC_9X3, CHEST_TITLE),
            Kind::Furnace => (FURNACE, MENU_FURNACE, FURNACE_TITLE),
            Kind::Table => return Ok(()),
        };
        let Some(entity) = world.entities.ensure(pos, name) else {
            return Ok(());
        };
        let slots = entity.slots().to_vec();
        self.cancel_eating(out)?;
        self.close_menu(world, out)?;
        let container_id = self.crafting.open(kind, Some(pos), slots);
        out.send(&OpenScreen {
            container_id,
            kind: menu,
            title: Nbt::String(title.into()),
        })?;
        self.send_menu(out)?;
        self.sync_menu(world, out)?;
        if kind == Kind::Chest {
            self.chest_lid(pos, true, world, out)?;
        }
        Ok(())
    }

    /// Uses the block at `pos`: opens a menu or lies down in a bed. Returns
    /// whether the block took the click.
    pub(super) fn interact_block(
        &mut self,
        pos: BlockPos,
        state: u32,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<bool, SessionError> {
        let Some(name) = self.config.blocks.short_name(state) else {
            return Ok(false);
        };
        match name {
            CRAFTING_TABLE => self.open_crafting_table(world, out)?,
            CHEST => self.open_block_menu(Kind::Chest, pos, world, out)?,
            FURNACE => self.open_block_menu(Kind::Furnace, pos, world, out)?,
            name if name.ends_with(BED_SUFFIX) => self.use_bed(pos, state, world, out)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Keeps the open chest or furnace menu in step with its block: slots
    /// other players or the furnace changed, the furnace's burn and cook
    /// progress, and closing the menu when the block is gone.
    pub(super) fn sync_menu(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let Some((kind, pos)) = self.crafting.open_block() else {
            return Ok(());
        };
        let name = match kind {
            Kind::Chest => CHEST,
            Kind::Furnace => FURNACE,
            Kind::Table => return Ok(()),
        };
        let is_block = world
            .block(pos.x, pos.y, pos.z)
            .and_then(|state| self.config.blocks.short_name(state))
            == Some(name);
        let Some(entity) = world.entities.get(pos).filter(|_| is_block) else {
            let container_id = self.crafting.container_id();
            let rest = self.crafting.close(&mut self.inventory, &self.config.items);
            self.throw_all(rest, out);
            out.send(&ClosedContainer { container_id })?;
            return self.send_inventory(out);
        };
        let properties = match entity {
            BlockEntity::Furnace(furnace) => Some(furnace.properties()),
            BlockEntity::Chest(_) => None,
        };
        let changes = self.crafting.sync_block(entity.slots(), properties);
        let container_id = self.crafting.container_id();
        if !changes.slots.is_empty() {
            let state_id = self.crafting.bump_state_id(&mut self.inventory);
            for slot in changes.slots {
                out.send(&ContainerSetSlot {
                    container_id,
                    state_id,
                    slot: slot as i16,
                    item: self.crafting.slot(&self.inventory, slot),
                })?;
            }
        }
        for (property, value) in changes.properties {
            out.send(&ContainerSetData {
                container_id,
                property,
                value,
            })?;
        }
        Ok(())
    }

    /// A block entity's items pop out of the broken block.
    pub(super) fn spill_block_entity(
        &mut self,
        pos: BlockPos,
        world: &mut ServerWorld,
        out: &mut Output,
    ) {
        let Some(entity) = world.entities.remove(pos) else {
            return;
        };
        for stack in entity.slots() {
            if !stack.is_empty() {
                self.spill(stack.clone(), pos, out);
            }
        }
    }

    /// The other half of a bed goes with the half that was broken.
    pub(super) fn break_bed_half(
        &mut self,
        pos: BlockPos,
        state: u32,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let Some(name) = self.config.blocks.short_name(state) else {
            return Ok(());
        };
        if !name.ends_with(BED_SUFFIX) {
            return Ok(());
        }
        let Some(head) = self.bed_head(pos, state) else {
            return Ok(());
        };
        let Some((dx, dz)) = self.bed_direction(state) else {
            return Ok(());
        };
        let other = if head == pos {
            BlockPos {
                x: pos.x - dx,
                y: pos.y,
                z: pos.z - dz,
            }
        } else {
            head
        };
        let same_bed = world
            .block(other.x, other.y, other.z)
            .and_then(|state| self.config.blocks.short_name(state))
            == Some(name);
        if same_bed {
            self.change_block(other, AIR, world, out)?;
        }
        Ok(())
    }

    /// The facing a placed block takes: chests and furnaces face the player.
    pub(super) fn oriented(&self, state: u32) -> u32 {
        let blocks = &self.config.blocks;
        let Some(name) = blocks.short_name(state) else {
            return state;
        };
        if name != CHEST && name != FURNACE {
            return state;
        }
        let facing = opposite(horizontal_facing(self.yaw));
        with_property(blocks, state, "facing", facing).unwrap_or(state)
    }

    /// Whether a click on a block interacts with it: sneaking with something
    /// in the hand places a block instead.
    pub(super) fn interacts_with_blocks(&self) -> bool {
        !(self.sneaking && !self.inventory.held_item().is_empty())
    }

    pub(super) fn bed_direction(&self, state: u32) -> Option<(i32, i32)> {
        let facing = property(&self.config.blocks, state, "facing")?;
        facing_delta(facing)
    }

    pub(super) fn bed_head(&self, pos: BlockPos, state: u32) -> Option<BlockPos> {
        let part = property(&self.config.blocks, state, "part")?;
        if part == "head" {
            return Some(pos);
        }
        let (dx, dz) = self.bed_direction(state)?;
        Some(BlockPos {
            x: pos.x + dx,
            y: pos.y,
            z: pos.z + dz,
        })
    }
}

/// The horizontal direction a yaw angle looks along.
pub(super) fn horizontal_facing(yaw: f32) -> &'static str {
    match ((yaw.rem_euclid(360.0) + 45.0) / 90.0) as i32 % 4 {
        0 => "south",
        1 => "west",
        2 => "north",
        _ => "east",
    }
}

pub(super) fn opposite(facing: &str) -> &'static str {
    match facing {
        "south" => "north",
        "west" => "east",
        "north" => "south",
        _ => "west",
    }
}

/// The block offset (x, z) one step along a horizontal facing.
pub(super) fn facing_delta(facing: &str) -> Option<(i32, i32)> {
    match facing {
        "north" => Some((0, -1)),
        "south" => Some((0, 1)),
        "west" => Some((-1, 0)),
        "east" => Some((1, 0)),
        _ => None,
    }
}
