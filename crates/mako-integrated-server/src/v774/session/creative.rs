//! Stacks a player in Creative throws out of the inventory screen (`1.21.11-own-creative-throw`).

use mako_protocol::v774::slot::Slot;
use mako_world_v774::stack_limit;

use super::{Output, Session};

/// What a thrown stack adds to a number that falls by one with every tick, and the number from which
/// on nothing is thrown. On the real server it was 75 stacks at once, then one a second, whether 5 or
/// 20 a second were asked for (runs 53170578890 and 53175521891).
const HASTE_OF_A_STACK: u32 = 20;
const MOST_HASTE: u32 = 1500;

impl Session {
    /// The stack leaves the player like one thrown with the drop key. What is too large for its item
    /// or comes too fast is dropped without a word.
    pub(super) fn throw_made(&mut self, stack: Slot, out: &mut Output) {
        if stack.is_empty()
            || stack.count > stack_limit(&self.config.items, &stack)
            || (self.guest && !self.may_make(&stack))
            || self.throw_haste >= MOST_HASTE
        {
            return;
        }
        self.throw_haste += HASTE_OF_A_STACK;
        self.throw(stack, out);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_world_v774::ItemRegistry;

    use super::super::{PlayerMode, ServerConfig};
    use super::*;
    use crate::v774::server::Guests;

    fn config() -> ServerConfig {
        let items = br#"{"minecraft:air": {}, "minecraft:stone": {}}"#;
        ServerConfig {
            items: Arc::new(ItemRegistry::from_items_report(items).unwrap()),
            ..Default::default()
        }
    }

    fn thrown(session: &mut Session, stacks: usize, item_id: i32) -> usize {
        let mut out = Output::default();
        for _ in 0..stacks {
            let stack = Slot {
                count: 64,
                item_id,
                ..Slot::empty()
            };
            session.throw_made(stack, &mut out);
        }
        out.drops.len()
    }

    /// Counted on the real server after 1, 2, 5, 10 and 20 seconds (run 53170578890).
    #[test]
    fn after_many_stacks_one_comes_back_each_second() {
        for (seconds, more) in [(1, 2), (2, 3), (5, 6), (10, 11), (20, 21)] {
            let mut session = Session::new(config());
            assert_eq!(thrown(&mut session, 2000, 1), 75);
            // The count itself took a little, as it did there.
            for _ in 0..seconds * 20 + 1 {
                session.tick(&mut Output::default()).unwrap();
            }
            assert_eq!(thrown(&mut session, 2000, 1), more, "{seconds} s");
        }
    }

    #[test]
    fn a_guest_throws_only_items_there_are() {
        let guests = Guests {
            mode: PlayerMode::Creative,
            commands: false,
        };
        let mut guest = Session::guest(config(), guests, None);
        assert_eq!(thrown(&mut guest, 1, 2), 0);
        assert_eq!(thrown(&mut guest, 1, -1), 0);
        assert_eq!(thrown(&mut guest, 1, 1), 1);
    }
}
