use mako_protocol::v774::entities::serverbound::{
    Interact, InteractKind, PlayerAction, UseItem, UseItemOn,
};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::serverbound::{SetHeldSlot, SwingArm};

use crate::dig::DESTROY_DELAY_TICKS;
use crate::raycast::{BlockHit, Direction};

pub const MAIN_HAND: i32 = 0;
pub const HOTBAR_SLOTS: i16 = 9;

const ACTION_START_DESTROY: i32 = 0;
const ACTION_CANCEL_DESTROY: i32 = 1;
const ACTION_STOP_DESTROY: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InteractionPacket {
    Swing(SwingArm),
    Action(PlayerAction),
    UseItemOn(UseItemOn),
    UseItem(UseItem),
    HeldSlot(SetHeldSlot),
    Attack(Interact),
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
        }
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

    pub fn press_attack(
        &mut self,
        hit: Option<&BlockHit>,
        instabuild: bool,
        progress: f32,
    ) -> Vec<InteractionPacket> {
        match hit {
            None => vec![self.swing()],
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

    /// A left click on an entity: the attack, then the swing.
    pub fn attack_entity(&mut self, target: i32, sneaking: bool) -> Vec<InteractionPacket> {
        let mut packets: Vec<InteractionPacket> = self.abort().into_iter().collect();
        packets.push(InteractionPacket::Attack(Interact {
            target,
            kind: InteractKind::Attack,
            sneaking,
        }));
        packets.push(self.swing());
        packets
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
        let sequence = self.next_sequence();
        match hit {
            Some(hit) => vec![InteractionPacket::UseItemOn(UseItemOn {
                hand: MAIN_HAND,
                location: block_pos(hit),
                direction: hit.face.id(),
                cursor: hit.cursor(),
                inside_block: hit.inside,
                world_border_hit: false,
                sequence,
            })],
            None => vec![InteractionPacket::UseItem(UseItem {
                hand: MAIN_HAND,
                sequence,
                yaw,
                pitch,
            })],
        }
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
                InteractionPacket::Swing(_) => "swing",
                InteractionPacket::Action(_) => "action",
                InteractionPacket::UseItemOn(_) => "use-on",
                InteractionPacket::UseItem(_) => "use",
                InteractionPacket::HeldSlot(_) => "held",
                InteractionPacket::Attack(_) => "attack",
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
        let packets = interactor.press_attack(Some(&hit(1, -61, 1, Direction::Up)), true, 0.0);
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
        let packets = interactor.press_attack(Some(&hit(1, -61, 1, Direction::Up)), false, 0.1);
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
        let packets = interactor.press_attack(None, false, 0.0);
        assert_eq!(kinds(&packets), ["swing"]);
        let packets = interactor.press_attack(None, true, 0.0);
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
        let packets = interactor.press_attack(Some(&target), false, per_tick);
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
        survival.press_attack(Some(&target), false, 0.5);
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
        creative.press_attack(Some(&target), true, 0.0);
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
        let packets = interactor.press_attack(Some(&plant), false, f32::INFINITY);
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
        interactor.press_attack(Some(&bedrock), false, 0.0);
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
    fn attacking_an_entity_cancels_digging_then_attacks_and_swings() {
        let mut interactor = Interactor::new();
        let hit = BlockHit {
            pos: [0, 64, 0],
            face: Direction::Up,
            hit: [0.5, 65.0, 0.5],
            inside: false,
        };
        interactor.press_attack(Some(&hit), false, 0.1);
        let packets = interactor.attack_entity(12, true);
        assert!(matches!(packets[0], InteractionPacket::Action(_)));
        assert!(matches!(
            packets[1],
            InteractionPacket::Attack(Interact {
                target: 12,
                kind: InteractKind::Attack,
                sneaking: true
            })
        ));
        assert!(matches!(packets[2], InteractionPacket::Swing(_)));
        assert_eq!(packets.len(), 3);
        assert!(interactor.digging().is_none());
    }
}
