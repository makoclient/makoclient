//! `/list` and `/seed`.

use mako_protocol::v774::nbt::Nbt;

use super::super::State;
use super::node::{Node, word};
use super::words::{Parsed, Words};
use super::{Answer, Entry, Ready, one};
use crate::v774::commands::{compound, string, text, tr};
use crate::v774::session::{Phase, SessionError};

pub(super) const ENTRIES: &[Entry] = &[
    Entry {
        names: &["list"],
        everybody: true,
        tree: alone,
        read: list,
    },
    Entry {
        names: &["seed"],
        everybody: false,
        tree: alone,
        read: seed,
    },
];

fn alone(name: &'static str) -> Node {
    word(name, true, Vec::new())
}

fn list(_: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    Ok(Box::new(|state, _, _| state.list()))
}

fn seed(_: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    Ok(Box::new(|state, _, _| state.seed()))
}

impl State {
    fn list(&self) -> Result<Answer, SessionError> {
        let names: Vec<&str> = self
            .peers
            .values()
            .filter(|peer| peer.session.phase() == Phase::Play)
            .map(|peer| peer.session.name())
            .collect();
        let with = vec![
            Nbt::Int(names.len() as i32),
            Nbt::Int(self.config.max_players as i32),
            text(&names.join(", ")),
        ];
        one(tr("commands.list.players", with))
    }

    fn seed(&self) -> Result<Answer, SessionError> {
        let seed = self.save.as_ref().map_or(0, |target| target.meta.seed);
        let seed = seed.to_string();
        let number = compound(vec![
            ("text", string(&seed)),
            ("color", string("green")),
            ("insertion", string(&seed)),
            (
                "click_event",
                compound(vec![
                    ("action", string("copy_to_clipboard")),
                    ("value", string(&seed)),
                ]),
            ),
            (
                "hover_event",
                compound(vec![
                    ("action", string("show_text")),
                    ("value", tr("chat.copy.click", Vec::new())),
                ]),
            ),
        ]);
        let with = vec![tr("chat.square_brackets", vec![number])];
        one(tr("commands.seed.success", with))
    }
}
