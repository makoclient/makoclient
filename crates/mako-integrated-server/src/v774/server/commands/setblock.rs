//! `/setblock` (`1.21.11-setblock-contents`, run 52177251734).

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::{BlockPos, CommandProperties};
use mako_world_v774::AIR;

use super::super::State;
use super::block::TypedBlock;
use super::node::{Node, argument, leaves, parser, word};
use super::place::Place;
use super::words::{Parsed, Words, unknown_word};
use super::{Answer, Entry, Ready, Source, one, refuse};
use crate::v774::commands::tr;
use crate::v774::session::{Output, SessionError};

pub(super) const ENTRIES: &[Entry] = &[Entry {
    names: &["setblock"],
    everybody: false,
    tree,
    read,
}];

/// What `/setblock` does with the block that is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Instead {
    /// It is gone, with what it holds.
    Replace,
    /// It breaks: it and what it holds drop.
    Destroy,
    /// It stays; only air is replaced.
    Keep,
}

fn tree(name: &'static str) -> Node {
    use CommandProperties as P;
    let ways = leaves(&["destroy", "keep", "replace", "strict"]);
    let block = argument("block", parser::BLOCK_STATE, P::None, true, ways);
    let place = argument("pos", parser::BLOCK_POS, P::None, false, vec![block]);
    word(name, false, vec![place])
}

fn read(words: &mut Words<'_>, state: &State) -> Parsed<Ready> {
    let place = words.place(true)?;
    let block = words.block(&state.config.blocks)?;
    let instead = match words.take() {
        None | Some((_, "replace" | "strict")) => Instead::Replace,
        Some((_, "destroy")) => Instead::Destroy,
        Some((_, "keep")) => Instead::Keep,
        Some((at, _)) => return unknown_word(at),
    };
    Ok(Box::new(move |state, source, out| {
        state.put_block(source, place, &block, instead, out)
    }))
}

impl State {
    fn put_block(
        &mut self,
        source: &Source,
        place: Place,
        block: &TypedBlock,
        instead: Instead,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let at = self.resolve(source, place).map(|v| v.floor() as i32);
        let pos = BlockPos {
            x: at[0],
            y: at[1],
            z: at[2],
        };
        let Some(before) = self.world.block(pos.x, pos.y, pos.z) else {
            return Ok(Err(refuse("argument.pos.outofworld", Vec::new())));
        };
        // `destroy` breaks even the very same block and puts it there again.
        let changes = match instead {
            Instead::Replace => block.state != before,
            Instead::Destroy => true,
            Instead::Keep => block.state != before && before == AIR,
        };
        if !changes {
            return Ok(Err(refuse("commands.setblock.failed", Vec::new())));
        }
        if instead == Instead::Destroy {
            self.drop_smelted(pos);
            let held = self.empty(pos);
            if let Some(peer) = self.peers.get_mut(&source.player) {
                peer.session.break_open(before, held, pos, out)?;
                let points = peer.session.block_experience(before, None);
                out.drop_experience(pos, points);
            }
        }
        self.set_block(pos, block.state);
        let with = at.map(Nbt::Int).to_vec();
        one(tr("commands.setblock.success", with))
    }
}
