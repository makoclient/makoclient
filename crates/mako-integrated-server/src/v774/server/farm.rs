//! Use clicks on animals: shears, food, buckets and dyes.

use mako_protocol::v774::entities::serverbound::{Interact, InteractKind};

use super::super::items::{BLOCK_PICKUP_DELAY, ItemDrop};
use super::super::mobs::{ItemUse, MobOutput};
use super::super::session::{Output, Phase};
use super::State;

const USE_REACH: f64 = 6.0;

/// Whether a player at `from` gets at a mob: the client reaches three blocks to its body, and it may
/// have moved since.
pub(super) fn within_reach(from: [f64; 3], mob: [f64; 3]) -> bool {
    let apart: f64 = (0..3).map(|axis| (mob[axis] - from[axis]).powi(2)).sum();
    apart <= USE_REACH * USE_REACH
}

impl State {
    /// A use click on a mob with what the player holds. Returns true when it was about a mob.
    pub(super) fn use_on_mob(&mut self, id: u64, interact: &Interact) -> bool {
        let InteractKind::Interact { hand } = interact.kind else {
            return false;
        };
        let Some(mob) = self.mobs.get(interact.target).map(|mob| mob.position) else {
            return false;
        };
        let Some(peer) = self.peers.get_mut(&id) else {
            return true;
        };
        let at = peer.session.position();
        if peer.session.phase() != Phase::Play
            || peer.session.vitals().dead
            || peer.session.is_spectator()
            || !within_reach(at, mob)
        {
            return true;
        }
        let Some(item) = peer.session.hand_item_name(hand) else {
            return true;
        };
        let mut out = MobOutput::default();
        let used = self.mobs.use_item(interact.target, &item, &mut out);
        let mut reply = Output::default();
        let spent = match used {
            ItemUse::Nothing => Ok(()),
            ItemUse::Eaten => peer.session.spend_held(hand, &mut reply),
            ItemUse::Wore => peer.session.wear_held_by(hand, 1, &mut reply),
            ItemUse::Milked => peer
                .session
                .fill_held(hand, "minecraft:milk_bucket", &mut reply)
                .map(|rest| {
                    if let Some(stack) = rest {
                        out.drops.push(ItemDrop {
                            stack,
                            position: [at[0], at[1] + 0.5, at[2]],
                            velocity: [0.0, 0.1, 0.0],
                            pickup_delay: BLOCK_PICKUP_DELAY,
                        });
                    }
                }),
        };
        if spent.is_ok() {
            self.reply(id, reply);
        }
        self.apply_mob_output(out);
        true
    }
}
