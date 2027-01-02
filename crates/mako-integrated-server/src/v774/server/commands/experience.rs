//! `/experience` and `/xp`.

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::CommandProperties;

use super::super::State;
use super::node::{Node, ONE, PLAYERS, argument, least, leaves, parser, players, word};
use super::who::{Target, Who, find};
use super::words::{Parsed, Words, unknown_word};
use super::{Answer, Entry, Ready, Source, one, refuse};
use crate::v774::commands::tr;
use crate::v774::session::{Output, SessionError};

pub(super) const ENTRIES: &[Entry] = &[Entry {
    names: &["xp", "experience"],
    everybody: false,
    tree,
    read,
}];

fn tree(name: &'static str) -> Node {
    let amount = |properties| {
        let units = leaves(&["levels", "points"]);
        argument("amount", parser::INTEGER, properties, true, units)
    };
    let any = CommandProperties::Int {
        min: None,
        max: None,
    };
    let target = argument(
        "target",
        parser::ENTITY,
        CommandProperties::Entity(ONE | PLAYERS),
        false,
        leaves(&["levels", "points"]),
    );
    let children = vec![
        word("add", false, vec![players(false, vec![amount(any)])]),
        word("set", false, vec![players(false, vec![amount(least(0))])]),
        word("query", false, vec![target]),
    ];
    word(name, false, children)
}

fn read(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let unit = |words: &mut Words<'_>| match words.take() {
        None | Some((_, "points")) => Ok(false),
        Some((_, "levels")) => Ok(true),
        Some((at, _)) => unknown_word(at),
    };
    match words.need()? {
        (_, "add") => {
            let who = words.players()?;
            let amount = words.whole(i32::MIN)?;
            let levels = unit(words)?;
            Ok(Box::new(move |state, source, out| {
                state.add_experience(source, &who, amount, levels, out)
            }))
        }
        (_, "set") => {
            let who = words.players()?;
            let amount = words.whole(0)?;
            let levels = unit(words)?;
            Ok(Box::new(move |state, source, out| {
                state.set_experience(source, &who, amount, levels, out)
            }))
        }
        (_, "query") => {
            let who = words.players()?;
            let levels = match words.need()? {
                (_, "levels") => true,
                (_, "points") => false,
                (at, _) => return unknown_word(at),
            };
            Ok(Box::new(move |state, source, _| {
                state.query_experience(source, &who, levels)
            }))
        }
        (at, _) => unknown_word(at),
    }
}

impl State {
    fn add_experience(
        &mut self,
        source: &Source,
        who: &Who,
        amount: i32,
        levels: bool,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        self.each_player(source, &found, out, |session, _, out| {
            if levels {
                let (level, _) = session.experience();
                session.set_level(level.saturating_add(amount), out)?;
            } else {
                session.change_points(amount, out)?;
            }
            Ok(true)
        })?;
        let unit = if levels { "levels" } else { "points" };
        let key = format!("commands.experience.add.{unit}.success");
        one(self.about(&key, vec![Nbt::Int(amount)], &found))
    }

    fn set_experience(
        &mut self,
        source: &Source,
        who: &Who,
        amount: i32,
        levels: bool,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        let done = self.each_player(source, &found, out, |session, _, out| {
            if levels {
                session.set_level(amount, out)?;
                return Ok(true);
            }
            session.set_points(amount, out)
        })?;
        if done.is_empty() {
            let key = "commands.experience.set.points.invalid";
            return Ok(Err(refuse(key, Vec::new())));
        }
        let unit = if levels { "levels" } else { "points" };
        let key = format!("commands.experience.set.{unit}.success");
        one(self.about(&key, vec![Nbt::Int(amount)], &found))
    }

    fn query_experience(
        &self,
        source: &Source,
        who: &Who,
        levels: bool,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        let [target @ Target::Player(player)] = found[..] else {
            return Ok(Err(refuse("argument.player.toomany", Vec::new())));
        };
        let (level, points) = self
            .peers
            .get(&player)
            .map_or((0, 0), |peer| peer.session.experience());
        let (unit, value) = if levels {
            ("levels", level)
        } else {
            ("points", points)
        };
        let with = vec![self.name_of(target), Nbt::Int(value)];
        one(tr(&format!("commands.experience.query.{unit}"), with))
    }
}
