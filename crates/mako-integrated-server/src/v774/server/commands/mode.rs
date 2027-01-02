//! `/gamemode`, `/defaultgamemode` and `/difficulty`.

use mako_protocol::Packet;
use mako_protocol::v774::hud::clientbound::ChangeDifficulty;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::CommandProperties;

use super::super::State;
use super::node::{Node, argument, leaves, parser, players, word};
use super::who::{Target, Who, find};
use super::words::{Parsed, Words, unknown_word, wrong};
use super::{Answer, Entry, Ready, Source, one, refuse};
use crate::save::GameMode;
use crate::v774::commands::tr;
use crate::v774::mobs::Difficulty;
use crate::v774::session::{Output, PlayerMode, SessionError};

pub(super) const ENTRIES: &[Entry] = &[
    Entry {
        names: &["gamemode"],
        everybody: false,
        tree: gamemode_tree,
        read: gamemode,
    },
    Entry {
        names: &["defaultgamemode"],
        everybody: false,
        tree: defaultgamemode_tree,
        read: defaultgamemode,
    },
    Entry {
        names: &["difficulty"],
        everybody: false,
        tree: difficulty_tree,
        read: difficulty,
    },
];

fn mode(children: Vec<Node>) -> Node {
    let none = CommandProperties::None;
    argument("gamemode", parser::GAME_MODE, none, true, children)
}

fn gamemode_tree(name: &'static str) -> Node {
    word(name, false, vec![mode(vec![players(true, Vec::new())])])
}

fn defaultgamemode_tree(name: &'static str) -> Node {
    word(name, false, vec![mode(Vec::new())])
}

fn difficulty_tree(name: &'static str) -> Node {
    let levels = leaves(&["peaceful", "easy", "normal", "hard"]);
    word(name, true, levels)
}

impl Words<'_> {
    fn mode(&mut self) -> Parsed<PlayerMode> {
        let (_, word) = self.need()?;
        PlayerMode::from_name(word).ok_or_else(|| {
            let with = vec![Nbt::String(word.into())];
            wrong("argument.gamemode.invalid", with, self.end)
        })
    }
}

fn gamemode(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let mode = words.mode()?;
    let who = if words.peek().is_some() {
        words.players()?
    } else {
        Who::Own
    };
    Ok(Box::new(move |state, source, out| {
        state.change_modes(source, mode, &who, out)
    }))
}

fn defaultgamemode(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let mode = words.mode()?;
    Ok(Box::new(move |state, _, _| state.default_mode(mode)))
}

fn difficulty(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let level = match words.take() {
        None => None,
        Some((at, word)) => match Difficulty::from_name(word) {
            None => return unknown_word(at),
            level => level,
        },
    };
    Ok(Box::new(move |state, _, _| match level {
        Some(level) => state.new_difficulty(level),
        None => state.which_difficulty(),
    }))
}

fn mode_name(mode: PlayerMode) -> Nbt {
    tr(&format!("gameMode.{}", mode.name()), Vec::new())
}

fn difficulty_name(difficulty: Difficulty) -> Nbt {
    let key = format!("options.difficulty.{}", difficulty.name());
    tr(&key, Vec::new())
}

impl State {
    pub(in crate::v774::server) fn set_difficulty(&mut self, difficulty: Difficulty) {
        self.mobs.set_difficulty(difficulty);
        for peer in self.peers.values_mut() {
            peer.session.set_difficulty(difficulty.index());
        }
        if let Ok(payload) = (ChangeDifficulty {
            difficulty: i32::from(difficulty.index()),
            locked: false,
        })
        .encode()
        {
            self.broadcast(&[payload]);
        }
    }

    fn change_modes(
        &mut self,
        source: &Source,
        mode: PlayerMode,
        who: &Who,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        let changed = self.each_player(source, &found, out, |session, _, out| {
            if session.mode() == mode {
                return Ok(false);
            }
            session.change_mode(mode, out)?;
            Ok(true)
        })?;
        let line = |target: &Target| {
            if *target == Target::Player(source.player) {
                tr("commands.gamemode.success.self", vec![mode_name(mode)])
            } else {
                let with = vec![self.name_of(*target), mode_name(mode)];
                tr("commands.gamemode.success.other", with)
            }
        };
        Ok(Ok(changed.iter().map(line).collect()))
    }

    fn default_mode(&mut self, mode: PlayerMode) -> Result<Answer, SessionError> {
        // An own world knows survival and creative; the player keeps their mode.
        if let Some(target) = &mut self.save {
            target.meta.game_mode = match mode {
                PlayerMode::Creative => GameMode::Creative,
                _ => GameMode::Survival,
            };
        }
        let with = vec![mode_name(mode)];
        one(tr("commands.defaultgamemode.success", with))
    }

    fn which_difficulty(&self) -> Result<Answer, SessionError> {
        let with = vec![difficulty_name(self.mobs.difficulty())];
        one(tr("commands.difficulty.query", with))
    }

    fn new_difficulty(&mut self, level: Difficulty) -> Result<Answer, SessionError> {
        if level == self.mobs.difficulty() {
            let with = vec![Nbt::String(level.name().into())];
            return Ok(Err(refuse("commands.difficulty.failure", with)));
        }
        self.set_difficulty(level);
        let with = vec![difficulty_name(level)];
        one(tr("commands.difficulty.success", with))
    }
}
