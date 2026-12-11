use mako_protocol::v774::entities::serverbound::{
    Interact, InteractKind, PlayerAction, UseItem, UseItemOn,
};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::serverbound::{SetHeldSlot, SwingArm};

use crate::combat::{AttackCooldown, EntityHit, EntityUse};
use crate::dig::DESTROY_DELAY_TICKS;
use crate::raycast::{BlockHit, Direction};

pub const MAIN_HAND: i32 = 0;
pub const OFF_HAND: i32 = 1;
pub const HOTBAR_SLOTS: i16 = 9;

const ACTION_START_DESTROY: i32 = 0;
const ACTION_CANCEL_DESTROY: i32 = 1;
const ACTION_STOP_DESTROY: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InteractionPacket {
    Attack(Interact),
    Swing(SwingArm),
    Action(PlayerAction),
    UseItemOn(UseItemOn),
    UseItem(UseItem),
    HeldSlot(SetHeldSlot),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Dig {
    pos: BlockPos,
    face: Direction,
    progress: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interactor {
    sequence: i32,
    digging: Option<Dig>,
    destroy_delay: u8,
    selected_slot: i16,
    cooldown: AttackCooldown,
}

impl Default for Interactor {
    fn default() -> Self {
        Self::new()
    }
}

impl Interactor {
    pub fn new() -> Self {
        Self {
            sequence: 0,
            digging: None,
            destroy_delay: 0,
            selected_slot: 0,
            cooldown: AttackCooldown::default(),
        }
    }

    /// Advances the attack charge by one tick. Called once per player tick.
    pub fn tick_attack(&mut self) {
        self.cooldown.tick();
    }

    /// Restarts the attack charge. The player tick calls this when the held stack changed
    /// (another slot, another item, or a different count), after `tick_attack`.
    pub fn reset_attack(&mut self) {
        self.cooldown.reset();
    }

    /// Sets the attack speed the charge uses from the next tick on. Vanilla applies the
    /// held item's attack speed one tick after a slot change.
    pub fn set_attack_speed(&mut self, attack_speed: f64) {
        self.cooldown.attack_speed = attack_speed;
    }

    /// The attack charge from 0 to 1, as the attack indicator and the server see it.
    pub fn attack_strength(&self, partial_ticks: f32) -> f32 {
        self.cooldown.strength_scale(partial_ticks)
    }

    /// Ticks a full attack charge takes with the current attack speed.
    pub fn attack_period(&self) -> f32 {
        self.cooldown.period_ticks()
    }

    pub fn selected_slot(&self) -> i16 {
        self.selected_slot
    }

    pub fn digging(&self) -> Option<BlockPos> {
        self.digging.map(|dig| dig.pos)
    }

    /// The block being dug and its break progress from 0 to 1.
    pub fn dig_progress(&self) -> Option<(BlockPos, f32)> {
        self.digging.map(|dig| (dig.pos, dig.progress.min(1.0)))
    }

    fn next_sequence(&mut self) -> i32 {
        self.sequence += 1;
        self.sequence
    }

    fn swing(&self) -> InteractionPacket {
        InteractionPacket::Swing(SwingArm { hand: MAIN_HAND })
    }

    fn action(&mut self, status: i32, pos: BlockPos, face: Direction) -> InteractionPacket {
        let sequence = self.next_sequence();
        InteractionPacket::Action(PlayerAction {
            status,
            location: pos,
            face: face.id() as i8,
            sequence,
        })
    }

    fn insta_break(&mut self, hit: &BlockHit) -> Vec<InteractionPacket> {
        let pos = block_pos(hit);
        let start = self.action(ACTION_START_DESTROY, pos, hit.face);
        let stop = self.action(ACTION_STOP_DESTROY, pos, hit.face);
        self.digging = None;
        self.destroy_delay = DESTROY_DELAY_TICKS;
        vec![self.swing(), start, stop]
    }

    fn abort(&mut self) -> Option<InteractionPacket> {
        let dig = self.digging.take()?;
        Some(self.action(ACTION_CANCEL_DESTROY, dig.pos, dig.face))
    }

    /// `progress` is the break progress one tick adds to this block. A block
    /// that breaks on the first tick only gets START, like vanilla.
    fn start_digging(&mut self, hit: &BlockHit, progress: f32) -> Vec<InteractionPacket> {
        let mut packets = vec![self.swing()];
        packets.extend(self.abort());
        let pos = block_pos(hit);
        packets.push(self.action(ACTION_START_DESTROY, pos, hit.face));
        if progress < 1.0 {
            self.digging = Some(Dig {
                pos,
                face: hit.face,
                progress: 0.0,
            });
        }
        packets
    }

    /// A click of the attack key. An entity under the crosshair is attacked (Interact then
    /// Swing, like vanilla), a block starts digging, and a miss only swings. Attacks and misses
    /// reset the attack charge.
    pub fn press_attack(
        &mut self,
        entity: Option<EntityHit>,
        hit: Option<&BlockHit>,
        sneaking: bool,
        instabuild: bool,
        progress: f32,
    ) -> Vec<InteractionPacket> {
        if let Some(entity) = entity {
            self.cooldown.reset();
            return vec![
                InteractionPacket::Attack(Interact {
                    target: entity.id,
                    kind: InteractKind::Attack,
                    sneaking,
                }),
                self.swing(),
            ];
        }
        match hit {
            None => {
                self.cooldown.reset();
                vec![self.swing()]
            }
            Some(hit) if instabuild => self.insta_break(hit),
            Some(hit) => self.start_digging(hit, progress),
        }
    }

    pub fn continue_attack(
        &mut self,
        hit: Option<&BlockHit>,
        instabuild: bool,
        progress: f32,
    ) -> Vec<InteractionPacket> {
        if self.destroy_delay > 0 {
            self.destroy_delay -= 1;
            return Vec::new();
        }
        let Some(hit) = hit else {
            return self.abort().into_iter().collect();
        };
        if instabuild {
            return self.insta_break(hit);
        }
        let pos = block_pos(hit);
        let Some(dig) = self.digging.as_mut().filter(|dig| dig.pos == pos) else {
            return self.start_digging(hit, progress);
        };
        dig.progress += progress;
        if dig.progress < 1.0 {
            return vec![self.swing()];
        }
        let face = dig.face;
        self.digging = None;
        self.destroy_delay = DESTROY_DELAY_TICKS;
        let stop = self.action(ACTION_STOP_DESTROY, pos, face);
        vec![self.swing(), stop]
    }

    /// A right click on an entity with `hand`: Interact At with the hit point relative to the
    /// entity's feet, then Interact unless that consumed the click, then a swing for entities
    /// that swing. The bool is true when the click was consumed and the item is not used.
    pub fn use_on_entity(
        &self,
        hand: i32,
        target: i32,
        location: [f32; 3],
        sneaking: bool,
        kind: EntityUse,
    ) -> (Vec<InteractionPacket>, bool) {
        let mut packets = vec![InteractionPacket::Attack(Interact {
            target,
            kind: InteractKind::InteractAt {
                x: location[0],
                y: location[1],
                z: location[2],
                hand,
            },
            sneaking,
        })];
        if kind == EntityUse::ConsumeAt {
            return (packets, true);
        }
        packets.push(InteractionPacket::Attack(Interact {
            target,
            kind: InteractKind::Interact { hand },
            sneaking,
        }));
        if kind == EntityUse::ConsumeSwing {
            packets.push(InteractionPacket::Swing(SwingArm { hand }));
            return (packets, true);
        }
        (packets, false)
    }

    pub fn release_attack(&mut self) -> Vec<InteractionPacket> {
        self.abort().into_iter().collect()
    }

    pub fn press_use(
        &mut self,
        hit: Option<&BlockHit>,
        yaw: f32,
        pitch: f32,
    ) -> Vec<InteractionPacket> {
        match hit {
            Some(hit) => vec![self.use_item_on_in(MAIN_HAND, hit)],
            None => vec![self.use_item_in(MAIN_HAND, yaw, pitch)],
        }
    }

    /// Use Item On the block under the crosshair with `hand`.
    pub fn use_item_on_in(&mut self, hand: i32, hit: &BlockHit) -> InteractionPacket {
        InteractionPacket::UseItemOn(UseItemOn {
            hand,
            location: block_pos(hit),
            direction: hit.face.id(),
            cursor: hit.cursor(),
            inside_block: hit.inside,
            world_border_hit: false,
            sequence: self.next_sequence(),
        })
    }

    /// Use Item for `hand` with nothing under the crosshair.
    pub fn use_item_in(&mut self, hand: i32, yaw: f32, pitch: f32) -> InteractionPacket {
        InteractionPacket::UseItem(UseItem {
            hand,
            sequence: self.next_sequence(),
            yaw,
            pitch,
        })
    }

    pub fn select_slot(&mut self, slot: i16) -> Option<InteractionPacket> {
        if !(0..HOTBAR_SLOTS).contains(&slot) || slot == self.selected_slot {
            return None;
        }
        self.selected_slot = slot;
        Some(InteractionPacket::HeldSlot(SetHeldSlot { slot }))
    }

    pub fn server_slot(&mut self, slot: i32) {
        if let Ok(slot) = i16::try_from(slot)
            && (0..HOTBAR_SLOTS).contains(&slot)
        {
            self.selected_slot = slot;
        }
    }
}

fn block_pos(hit: &BlockHit) -> BlockPos {
    BlockPos {
        x: hit.pos[0],
        y: hit.pos[1],
        z: hit.pos[2],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(x: i32, y: i32, z: i32, face: Direction) -> BlockHit {
        BlockHit {
            pos: [x, y, z],
            face,
            hit: [f64::from(x) + 0.5, f64::from(y) + 1.0, f64::from(z) + 0.5],
            inside: false,
        }
    }

    fn kinds(packets: &[InteractionPacket]) -> Vec<&'static str> {
        packets
            .iter()
            .map(|packet| match packet {
                InteractionPacket::Attack(_) => "attack",
                InteractionPacket::Swing(_) => "swing",
                InteractionPacket::Action(_) => "action",
                InteractionPacket::UseItemOn(_) => "use-on",
                InteractionPacket::UseItem(_) => "use",
                InteractionPacket::HeldSlot(_) => "held",
            })
            .collect()
    }

    fn status(packet: &InteractionPacket) -> i32 {
        match packet {
            InteractionPacket::Action(action) => action.status,
            other => panic!("expected an action, got {other:?}"),
        }
    }

    fn statuses(packets: &[InteractionPacket]) -> Vec<i32> {
        packets
            .iter()
            .filter(|packet| matches!(packet, InteractionPacket::Action(_)))
            .map(status)
            .collect()
    }

    #[test]
    fn creative_press_swings_then_starts_then_stops() {
        let mut interactor = Interactor::new();
        let packets =
            interactor.press_attack(None, Some(&hit(1, -61, 1, Direction::Up)), false, true, 0.0);
        assert_eq!(kinds(&packets), ["swing", "action", "action"]);
        let InteractionPacket::Action(start) = packets[1] else {
            panic!("expected an action");
        };
        assert_eq!(start.status, ACTION_START_DESTROY);
        assert_eq!(start.location, BlockPos { x: 1, y: -61, z: 1 });
        assert_eq!(start.face, 1);
        assert_eq!(start.sequence, 1);
        let InteractionPacket::Action(stop) = packets[2] else {
            panic!("expected an action");
        };
        assert_eq!(stop.status, ACTION_STOP_DESTROY);
        assert_eq!(stop.sequence, 2);
        assert_eq!(interactor.digging(), None);
    }

    #[test]
    fn survival_press_starts_and_release_cancels() {
        let mut interactor = Interactor::new();
        let packets = interactor.press_attack(
            None,
            Some(&hit(1, -61, 1, Direction::Up)),
            false,
            false,
            0.1,
        );
        assert_eq!(kinds(&packets), ["swing", "action"]);
        assert_eq!(interactor.digging(), Some(BlockPos { x: 1, y: -61, z: 1 }));
        let packets = interactor.release_attack();
        assert_eq!(kinds(&packets), ["action"]);
        let InteractionPacket::Action(cancel) = packets[0] else {
            panic!("expected an action");
        };
        assert_eq!(cancel.status, ACTION_CANCEL_DESTROY);
        assert_eq!(cancel.location, BlockPos { x: 1, y: -61, z: 1 });
        assert_eq!(interactor.digging(), None);
        assert!(interactor.release_attack().is_empty());
    }

    #[test]
    fn attacking_air_only_swings() {
        let mut interactor = Interactor::new();
        let packets = interactor.press_attack(None, None, false, false, 0.0);
        assert_eq!(kinds(&packets), ["swing"]);
        let packets = interactor.press_attack(None, None, false, true, 0.0);
        assert_eq!(kinds(&packets), ["swing"]);
    }

    #[test]
    fn retargeting_aborts_the_old_block_before_starting_the_new_one() {
        let mut interactor = Interactor::new();
        let target = hit(1, -61, 1, Direction::Up);
        let other = hit(2, -61, 1, Direction::Up);
        let packets = interactor.continue_attack(Some(&target), false, 0.1);
        assert_eq!(kinds(&packets), ["swing", "action"]);
        assert_eq!(interactor.digging(), Some(BlockPos { x: 1, y: -61, z: 1 }));
        assert_eq!(
            kinds(&interactor.continue_attack(Some(&target), false, 0.1)),
            ["swing"]
        );
        let packets = interactor.continue_attack(Some(&other), false, 0.1);
        assert_eq!(kinds(&packets), ["swing", "action", "action"]);
        let InteractionPacket::Action(abort) = packets[1] else {
            panic!("expected an action");
        };
        assert_eq!(abort.status, ACTION_CANCEL_DESTROY);
        assert_eq!(abort.location, BlockPos { x: 1, y: -61, z: 1 });
        assert_eq!(status(&packets[2]), ACTION_START_DESTROY);
        assert_eq!(interactor.digging(), Some(BlockPos { x: 2, y: -61, z: 1 }));
        assert_eq!(
            interactor.dig_progress(),
            Some((BlockPos { x: 2, y: -61, z: 1 }, 0.0))
        );

        let packets = interactor.continue_attack(None, false, 0.0);
        assert_eq!(statuses(&packets), [ACTION_CANCEL_DESTROY]);
        assert_eq!(interactor.digging(), None);
        assert!(interactor.continue_attack(None, false, 0.0).is_empty());
    }

    #[test]
    fn survival_digging_stops_once_progress_reaches_one() {
        let mut interactor = Interactor::new();
        let target = hit(1, -61, 1, Direction::Up);
        let per_tick = 0.25;
        let packets = interactor.press_attack(None, Some(&target), false, false, per_tick);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);
        for tick in 1..4 {
            let packets = interactor.continue_attack(Some(&target), false, per_tick);
            assert_eq!(kinds(&packets), ["swing"], "tick {tick}");
            let (_, progress) = interactor.dig_progress().unwrap();
            assert!((progress - per_tick * tick as f32).abs() < 1e-6);
        }
        let packets = interactor.continue_attack(Some(&target), false, per_tick);
        assert_eq!(kinds(&packets), ["swing", "action"]);
        let InteractionPacket::Action(stop) = packets[1] else {
            panic!("expected an action");
        };
        assert_eq!(stop.status, ACTION_STOP_DESTROY);
        assert_eq!(stop.location, BlockPos { x: 1, y: -61, z: 1 });
        assert_eq!(stop.sequence, 2);
        assert_eq!(interactor.dig_progress(), None);
        assert!(interactor.release_attack().is_empty());
    }

    #[test]
    fn a_broken_block_waits_five_ticks_before_the_next_dig() {
        let target = hit(1, -61, 1, Direction::Up);
        let next = hit(1, -62, 1, Direction::Up);
        let mut survival = Interactor::new();
        survival.press_attack(None, Some(&target), false, false, 0.5);
        survival.continue_attack(Some(&target), false, 0.5);
        let packets = survival.continue_attack(Some(&target), false, 0.5);
        assert_eq!(statuses(&packets), [ACTION_STOP_DESTROY]);
        for _ in 0..DESTROY_DELAY_TICKS {
            assert!(survival.continue_attack(Some(&next), false, 0.5).is_empty());
        }
        let packets = survival.continue_attack(Some(&next), false, 0.5);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);

        let other = hit(2, -61, 1, Direction::Up);
        let mut creative = Interactor::new();
        creative.press_attack(None, Some(&target), false, true, 0.0);
        for _ in 0..DESTROY_DELAY_TICKS {
            assert!(creative.continue_attack(Some(&other), true, 0.0).is_empty());
        }
        let packets = creative.continue_attack(Some(&other), true, 0.0);
        assert_eq!(kinds(&packets), ["swing", "action", "action"]);
    }

    #[test]
    fn instant_blocks_only_send_start_and_need_no_delay() {
        let mut interactor = Interactor::new();
        let plant = hit(1, -60, 1, Direction::Up);
        let packets = interactor.press_attack(None, Some(&plant), false, false, f32::INFINITY);
        assert_eq!(kinds(&packets), ["swing", "action"]);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);
        assert_eq!(interactor.digging(), None);
        let next = hit(2, -60, 1, Direction::Up);
        let packets = interactor.continue_attack(Some(&next), false, 1.0);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);
    }

    #[test]
    fn an_unbreakable_block_is_dug_forever() {
        let mut interactor = Interactor::new();
        let bedrock = hit(0, -64, 0, Direction::Up);
        interactor.press_attack(None, Some(&bedrock), false, false, 0.0);
        for _ in 0..1000 {
            let packets = interactor.continue_attack(Some(&bedrock), false, 0.0);
            assert_eq!(kinds(&packets), ["swing"]);
        }
        assert_eq!(
            interactor.dig_progress(),
            Some((BlockPos { x: 0, y: -64, z: 0 }, 0.0))
        );
    }

    #[test]
    fn use_on_a_block_carries_target_face_cursor_and_sequence() {
        let mut interactor = Interactor::new();
        let packets = interactor.press_use(Some(&hit(3, -62, 0, Direction::Up)), 15.0, 60.0);
        let [InteractionPacket::UseItemOn(packet)] = packets[..] else {
            panic!("expected a use-on packet");
        };
        assert_eq!(packet.hand, MAIN_HAND);
        assert_eq!(packet.location, BlockPos { x: 3, y: -62, z: 0 });
        assert_eq!(packet.direction, 1);
        assert_eq!(packet.cursor, [0.5, 1.0, 0.5]);
        assert!(!packet.inside_block);
        assert!(!packet.world_border_hit);
        assert_eq!(packet.sequence, 1);
    }

    #[test]
    fn use_without_a_target_sends_use_item_with_the_look_angles() {
        let mut interactor = Interactor::new();
        let packets = interactor.press_use(None, 15.0, 60.0);
        let [InteractionPacket::UseItem(packet)] = packets[..] else {
            panic!("expected a use packet");
        };
        assert_eq!(packet.hand, MAIN_HAND);
        assert_eq!(packet.yaw, 15.0);
        assert_eq!(packet.pitch, 60.0);
        assert_eq!(packet.sequence, 1);
    }

    #[test]
    fn slot_selection_is_sent_once() {
        let mut interactor = Interactor::new();
        assert!(interactor.select_slot(0).is_none());
        let packet = interactor.select_slot(4).unwrap();
        assert_eq!(packet, InteractionPacket::HeldSlot(SetHeldSlot { slot: 4 }));
        assert!(interactor.select_slot(4).is_none());
        assert!(interactor.select_slot(9).is_none());
        assert!(interactor.select_slot(-1).is_none());
        assert_eq!(interactor.selected_slot(), 4);
        interactor.server_slot(2);
        assert_eq!(interactor.selected_slot(), 2);
        assert!(interactor.select_slot(2).is_none());
        interactor.server_slot(11);
        assert_eq!(interactor.selected_slot(), 2);
    }

    #[test]
    fn attacking_an_entity_sends_interact_then_swing_and_resets_the_charge() {
        let mut interactor = Interactor::new();
        assert_eq!(interactor.attack_strength(0.5), 1.0);
        let target = EntityHit {
            id: 1000,
            distance_sq: 4.0,
        };
        let packets = interactor.press_attack(Some(target), None, true, false, 0.0);
        assert!(matches!(
            packets[..],
            [
                InteractionPacket::Attack(Interact {
                    target: 1000,
                    kind: InteractKind::Attack,
                    sneaking: true,
                }),
                InteractionPacket::Swing(_)
            ]
        ));
        interactor.tick_attack();
        // Bare hand: 4 attacks a second, a 5 tick period. Traces show 0.3 on the attack tick.
        assert!((interactor.attack_strength(0.5) - 0.3).abs() < 1.0e-6);
    }

    #[test]
    fn a_miss_and_a_held_item_change_reset_the_charge_but_holding_does_not_attack_again() {
        let mut interactor = Interactor::new();
        let packets = interactor.press_attack(None, None, false, false, 0.0);
        assert!(matches!(packets[..], [InteractionPacket::Swing(_)]));
        for _ in 0..5 {
            interactor.tick_attack();
        }
        assert_eq!(interactor.attack_strength(0.5), 1.0);
        assert!(interactor.select_slot(1).is_some());
        interactor.tick_attack();
        interactor.reset_attack();
        assert_eq!(interactor.attack_strength(0.0), 0.0);
        assert!(interactor.continue_attack(None, false, 0.0).is_empty());
    }

    #[test]
    fn the_sword_charge_takes_twelve_and_a_half_ticks() {
        let mut interactor = Interactor::new();
        interactor.set_attack_speed(1.6);
        interactor.press_attack(None, None, false, false, 0.0);
        interactor.tick_attack();
        assert!((interactor.attack_strength(0.5) - 0.12).abs() < 1.0e-6);
    }
}
