//! `/give` and `/clear`.

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::CommandProperties;
use mako_protocol::v774::slot::Slot;

use super::super::State;
use super::item::{in_brackets, item};
use super::node::{Node, argument, count, parser, players, word};
use super::who::{Target, Who, find};
use super::words::{Parsed, Words};
use super::{Answer, Entry, Ready, Source, one, refuse};
use crate::v774::commands::text;
use crate::v774::session::{Output, SessionError};

/// `/give` hands over at most this many full stacks (recorded: 6400 of stone).
const MAX_GIVEN_STACKS: i32 = 100;

pub(super) const ENTRIES: &[Entry] = &[
    Entry {
        names: &["give"],
        everybody: false,
        tree: give_tree,
        read: give,
    },
    Entry {
        names: &["clear"],
        everybody: false,
        tree: clear_tree,
        read: clear,
    },
];

fn give_tree(name: &'static str) -> Node {
    let count = vec![count("count", 1)];
    let none = CommandProperties::None;
    let item = argument("item", parser::ITEM_STACK, none, true, count);
    word(name, false, vec![players(false, vec![item])])
}

fn clear_tree(name: &'static str) -> Node {
    let most = vec![count("maxCount", 0)];
    let none = CommandProperties::None;
    let item = argument("item", parser::ITEM_PREDICATE, none, true, most);
    word(name, true, vec![players(true, vec![item])])
}

fn give(words: &mut Words<'_>, state: &State) -> Parsed<Ready> {
    let who = words.players()?;
    let item = item(words, state)?;
    let count = match words.peek() {
        Some(_) => words.whole(1)?,
        None => 1,
    };
    Ok(Box::new(move |state, source, out| {
        state.give(source, &who, &item, count, out)
    }))
}

fn clear(words: &mut Words<'_>, state: &State) -> Parsed<Ready> {
    let who = match words.peek() {
        Some(_) => words.players()?,
        None => Who::Own,
    };
    let item = match words.peek() {
        Some("*") => {
            words.take();
            None
        }
        Some(_) => Some(item(words, state)?),
        None => None,
    };
    let most = match words.peek() {
        Some(_) => Some(words.whole(0)?),
        None => None,
    };
    Ok(Box::new(move |state, source, out| {
        state.clear(source, &who, item.as_deref(), most, out)
    }))
}

impl State {
    fn give(
        &mut self,
        source: &Source,
        who: &Who,
        name: &str,
        count: i32,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        let items = self.config.items.clone();
        let Some((index, entry)) = items.index(name).zip(items.by_name(name)) else {
            return Ok(Err(refuse("argument.item.id.invalid", vec![text(name)])));
        };
        let shown = in_brackets(name, entry);
        let stack = entry.max_stack_size.max(1);
        let most = stack.saturating_mul(MAX_GIVEN_STACKS);
        if count > most {
            let with = vec![Nbt::Int(most), shown];
            return Ok(Err(refuse("commands.give.failed.toomanyitems", with)));
        }
        self.each_player(source, &found, out, |session, _, out| {
            let mut left = count;
            while left > 0 {
                let part = Slot {
                    count: left.min(stack),
                    item_id: i32::from(index),
                    added: Vec::new(),
                    removed: Vec::new(),
                };
                left -= part.count;
                let rest = session.give(part, out)?;
                if !rest.is_empty() {
                    session.throw(rest, out);
                }
            }
            Ok(true)
        })?;
        let with = vec![Nbt::Int(count), shown];
        one(self.about("commands.give.success", with, &found))
    }

    fn clear(
        &mut self,
        source: &Source,
        who: &Who,
        item: Option<&str>,
        most: Option<i32>,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        let item = item
            .and_then(|name| self.config.items.index(name))
            .map(i32::from);
        let mut taken = 0;
        self.each_player(source, &found, out, |session, _, out| {
            taken += session.take_items(item, most, out)?;
            Ok(true)
        })?;
        if taken == 0 {
            let mut with = Vec::new();
            let key = if let [target] = found[..] {
                // Only the bare name here, without hover and click (recorded).
                let name = match target {
                    Target::Player(player) => self.peers.get(&player),
                    Target::Mob(_) => None,
                };
                let name = name.map_or("", |peer| peer.session.name());
                with.push(Nbt::String(name.into()));
                "clear.failed.single"
            } else {
                with.push(Nbt::Int(found.len() as i32));
                "clear.failed.multiple"
            };
            return Ok(Err(refuse(key, with)));
        }
        let key = if most == Some(0) {
            "commands.clear.test"
        } else {
            "commands.clear.success"
        };
        one(self.about(key, vec![Nbt::Int(taken)], &found))
    }
}
