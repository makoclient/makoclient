//! The clicks between two ticks. The real client only counts them; its next tick handles them kind
//! by kind (hotbar, swap hands, drop, attack, use, pick), whatever order they came in, with the
//! crosshair target the tick began with (`1.21.11-pvp` `key_order`, `click_twice`).

use mako_physics_v774::combat::{EntityHit, entity_reach_distance};
use mako_physics_v774::interact::HOTBAR_SLOTS;
use mako_protocol::v774::play::serverbound::{PickItemFromBlock, PickItemFromEntity};

use super::*;

/// Player Action statuses (minecraft-data pc/1.21.11).
const ACTION_DROP_STACK: i32 = 3;
const ACTION_DROP_ITEM: i32 = 4;
const ACTION_SWAP_HANDS: i32 = 6;
const OFF_HAND_MENU_SLOT: usize = 45;
/// A miss delay that does not run down: a key held while a screen closes does nothing until it is
/// released (`close_held_long`, 390 ticks).
const UNTIL_RELEASED: u8 = u8::MAX;

/// A key that acts once per press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Hotbar(i16),
    SwapHands,
    /// The whole stack with Control held.
    Drop {
        stack: bool,
    },
    Attack,
    Use,
    /// With the block's data while Control is held.
    Pick {
        data: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub(super) struct Clicks {
    hotbar: [u8; HOTBAR_SLOTS as usize],
    swap: u8,
    drop: u8,
    drop_stack: bool,
    attack: u8,
    use_item: u8,
    pick: u8,
    pick_data: bool,
}

/// What the crosshair is on: the block, and an entity in front of it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Aim {
    pub block: Option<BlockHit>,
    pub entity: Option<EntityHit>,
    /// The weapon does not reach the entity, or only the weapon does and the hands do not.
    pub not_hit: bool,
    pub too_far: bool,
    /// How far along the look ray the weapon starts to hit.
    pub from: f64,
}

/// The keys do nothing while a screen is open. A dig waits until it closes and ends then, a meal
/// goes on, and a use click that came just before the screen acts after it, but an attack click
/// is lost (`close_after_dig`, `eat_chest`, `use_chest_close_3`, `click_chest_close_3`). A key
/// opens its screen inside the tick, so the rest of that tick still finds the held keys up
/// (`dig_inventory`, `eat_open_0`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Screen {
    #[default]
    None,
    OpenedByKey,
    Open,
}

impl LocalPlayer {
    /// Counts a press for the next tick.
    pub fn press(&mut self, key: Key) {
        if self.dead || self.loading {
            return;
        }
        let clicks = &mut self.clicks;
        let count = match key {
            Key::Hotbar(slot) => {
                match usize::try_from(slot)
                    .ok()
                    .and_then(|slot| clicks.hotbar.get_mut(slot))
                {
                    Some(count) => count,
                    None => return,
                }
            }
            Key::SwapHands => &mut clicks.swap,
            Key::Drop { stack } => {
                clicks.drop_stack = stack;
                &mut clicks.drop
            }
            Key::Attack => {
                self.attack_held = true;
                &mut clicks.attack
            }
            Key::Use => {
                self.use_down = true;
                &mut clicks.use_item
            }
            Key::Pick { data } => {
                clicks.pick_data = data;
                &mut clicks.pick
            }
        };
        *count = count.saturating_add(1);
    }

    /// Keys that are down without a press of their own, for replays.
    #[doc(hidden)]
    pub fn hold(&mut self, attack: bool, use_item: bool) {
        self.attack_held = attack;
        self.use_down = use_item;
    }

    pub fn release_attack(&mut self) {
        self.attack_held = false;
    }

    pub fn release_use(&mut self) {
        self.use_down = false;
    }

    pub(super) fn aim(&self, world: &impl CollisionWorld) -> Aim {
        let block = self.crosshair_hit(world);
        let Some(view) = world.dig_world() else {
            return Aim {
                block,
                ..Aim::default()
            };
        };
        let targets = || self.pick_targets(view.world);
        let hands = || self.crosshair_entity(block.as_ref(), targets());
        let Some(range) = self.held_attack.range else {
            return Aim {
                block,
                entity: hands(),
                ..Aim::default()
            };
        };
        let weapon = self.weapon_target(block.as_ref(), targets());
        // Out of the weapon's reach a block counts before an entity the hands reach.
        let entity = weapon.or_else(|| hands().filter(|_| block.is_none()));
        let too_far = entity.is_some_and(|hit| {
            entity_reach_distance(self.eye_array(), &hit.bounds)
                > self.player.attributes.entity_interaction_range
        });
        let from = weapon.map_or(0.0, |_| f64::from(self.reach(range)[0]));
        Aim {
            block,
            entity,
            not_hit: weapon.is_none(),
            too_far,
            from,
        }
    }

    /// The keys of one tick, before the player moves.
    pub(super) fn handle_keys(
        &mut self,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        match self.screen {
            Screen::None => {}
            Screen::OpenedByKey => self.screen = Screen::Open,
            Screen::Open => {
                self.miss_delay = UNTIL_RELEASED;
                self.refresh_hands(world);
                return;
            }
        }
        let mut clicks = std::mem::take(&mut self.clicks);
        for (slot, count) in (0..).zip(&mut clicks.hotbar) {
            if *count > 0 {
                *count -= 1;
                self.select_slot(slot);
            }
        }
        self.clicks.hotbar = clicks.hotbar;
        self.refresh_hands(world);
        let spectator = self.game_mode == GAME_MODE_SPECTATOR;
        if !spectator {
            for _ in 0..clicks.swap {
                out.push(hand_action(ACTION_SWAP_HANDS));
            }
            for _ in 0..clicks.drop {
                self.drop_held(clicks.drop_stack, out);
            }
        }
        self.item_user.tick_delay();
        if self.miss_delay != UNTIL_RELEASED {
            self.miss_delay = self.miss_delay.saturating_sub(1);
        }
        let clicked = clicks.attack > 0 || clicks.use_item > 0 || clicks.pick > 0;
        let aim = if clicked || self.attack_held || self.use_down {
            self.aim(world)
        } else {
            Aim::default()
        };
        if self.item_user.is_using() {
            if !self.use_down {
                self.release_item(moving, out);
            }
        } else {
            for _ in 0..clicks.attack {
                self.attack(world, aim, out);
            }
            for _ in 0..clicks.use_item {
                self.try_use(world, aim, out);
            }
            for _ in 0..clicks.pick {
                self.pick(aim, clicks.pick_data, out);
            }
        }
        if self.use_down && self.item_user.may_repeat() {
            self.try_use(world, aim, out);
        }
        self.keep_attacking(world, aim, out);
        self.broken_now = None;
    }

    /// The use key does nothing while a block is being dug (`dig_use`).
    fn try_use(&mut self, world: &impl CollisionWorld, aim: Aim, out: &mut Vec<Outgoing>) {
        if self.interactor.is_destroying() {
            return;
        }
        self.item_user.wait();
        let at = out.len();
        self.use_item(world, aim, out);
        if out.len() > at {
            self.send_selected_before(at, out);
        }
    }

    fn release_item(&mut self, moving: &impl CollisionWorld, out: &mut Vec<Outgoing>) {
        let action = self.active_use().action;
        let held_ticks = self.item_user.use_ticks();
        self.send_selected_before(out.len(), out);
        out.push(Outgoing::Interact(InteractionPacket::Action(
            self.item_user.release(),
        )));
        let wet = UseContext {
            wet: self.is_wet(),
            ..UseContext::default()
        };
        if let Some(level) = action.riptide_launch(held_ticks, wet) {
            self.player.start_riptide(level, moving);
        }
    }

    /// The stack leaves the hand at once; only a hand that held something swings.
    fn drop_held(&mut self, whole: bool, out: &mut Vec<Outgoing>) {
        out.push(hand_action(if whole {
            ACTION_DROP_STACK
        } else {
            ACTION_DROP_ITEM
        }));
        if self.held.is_empty() {
            return;
        }
        self.shrink(false, if whole { self.held.count } else { 1 });
        out.push(Outgoing::Interact(self.interactor.swing_in(MAIN_HAND)));
    }

    /// Whether a screen takes the keys, and whether a key of the player opened it.
    pub fn set_screen(&mut self, open: bool, by_key: bool) {
        self.screen = match (open, self.screen) {
            (false, _) => Screen::None,
            (true, Screen::None) if by_key => Screen::OpenedByKey,
            (true, Screen::None) => Screen::Open,
            (true, screen) => screen,
        };
        if open {
            self.attack_held = false;
            self.use_down = false;
        }
    }

    /// Puts what a used up stack leaves into the empty hand.
    pub(super) fn leave(&mut self, offhand: bool, left: Slot) {
        let hand = if offhand {
            &mut self.offhand
        } else {
            &mut self.held
        };
        if !hand.is_empty() || left.is_empty() {
            return;
        }
        *hand = left.clone();
        if let Some((_, stack)) = self.spent.last_mut() {
            *stack = left;
        }
    }

    /// Takes one of the stack that was used, which creative mode does not.
    pub(super) fn spend(&mut self, offhand: bool) {
        if !self.player.abilities.instabuild {
            self.shrink(offhand, 1);
        }
    }

    fn shrink(&mut self, offhand: bool, by: i32) {
        let slot = if offhand {
            Some(OFF_HAND_MENU_SLOT)
        } else {
            player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))
        };
        let (stack, held_use) = if offhand {
            (&mut self.offhand, &mut self.offhand_use)
        } else {
            (&mut self.held, &mut self.held_use)
        };
        stack.count -= by;
        if stack.is_empty() {
            // It stays the tool of a dig it started, too (`drop`).
            if !offhand && same_item(stack, &self.dig_tool) {
                self.dig_tool = Slot::empty();
            }
            *stack = Slot::empty();
            *held_use = HeldUse::default();
            if !offhand {
                self.held_attack = HeldAttack::default();
            }
            // The real client goes on using an emptied stack until the server ends it.
            if self.using_offhand == offhand {
                self.using_id = stack.item_id;
                self.item_user.set_block_delay(None);
            }
        }
        if let Some(slot) = slot {
            self.spent.retain(|(at, _)| *at != slot);
            self.spent.push((slot, stack.clone()));
        }
    }

    fn pick(&mut self, aim: Aim, include_data: bool, out: &mut Vec<Outgoing>) {
        if let Some(entity) = aim.entity {
            out.push(Outgoing::PickEntity(PickItemFromEntity {
                entity_id: entity.id,
                include_data,
            }));
        } else if let Some(hit) = aim.block {
            let [x, y, z] = hit.pos;
            out.push(Outgoing::PickBlock(PickItemFromBlock {
                position: BlockPos { x, y, z },
                include_data,
            }));
        }
    }

    /// The stacks in both hands as the client has them now, drops of its own included.
    pub(super) fn refresh_hands(&mut self, world: &impl CollisionWorld) {
        let Some(view) = world.dig_world() else {
            return;
        };
        let empty = Slot::empty();
        let spent = |menu: usize| {
            let left = self.spent.iter().find(|(at, _)| *at == menu);
            left.map(|(_, left)| left)
        };
        let current = player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))
            .and_then(|menu| spent(menu).or(view.world.inventory.player_slots.get(menu)))
            .unwrap_or(&empty);
        let offhand = spent(OFF_HAND_MENU_SLOT).unwrap_or(view.world.inventory.offhand_item());
        let offhand = (*offhand != self.offhand).then(|| offhand.clone());
        if *current != self.held {
            self.held = current.clone();
            let registries = &view.world.registries;
            self.held_use = self.dig_data.held_use(&self.held, registries);
            self.held_attack = self.dig_data.held_attack(&self.held, registries);
            self.remainders[0] = self.dig_data.remainder(&self.held, registries);
        }
        if let Some(offhand) = offhand {
            self.offhand = offhand;
            self.remainders[1] = self
                .dig_data
                .remainder(&self.offhand, &view.world.registries);
            self.offhand_use = self
                .dig_data
                .held_use(&self.offhand, &view.world.registries);
        }
    }

    /// A use ends without a packet when another item is in the hand that uses it.
    pub(super) fn stop_changed_use(&mut self) {
        let hand = if self.using_offhand {
            &self.offhand
        } else {
            &self.held
        };
        if self.item_user.is_using() && hand.item_id != self.using_id {
            self.item_user.stop();
        }
    }

    /// Puts what drops and uses left into the inventory, before the server answers.
    pub fn commit_spent(&mut self, world: &mut World) {
        for (slot, left) in self.spent.drain(..) {
            if let Some(cell) = world.inventory.player_slots.get_mut(slot) {
                *cell = left;
            }
        }
    }
}

/// The same item with the same components, whatever the count.
pub(super) fn same_item(a: &Slot, b: &Slot) -> bool {
    a.item_id == b.item_id && a.added == b.added && a.removed == b.removed
}

fn hand_action(status: i32) -> Outgoing {
    Outgoing::Interact(InteractionPacket::Action(PlayerAction {
        status,
        location: BlockPos { x: 0, y: 0, z: 0 },
        face: 0,
        sequence: 0,
    }))
}
