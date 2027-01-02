//! `/say`, `/me`, `/msg` and `/teammsg`, with their other names.

use super::super::State;
use super::super::chat::{Said, Way};
use super::node::{message, players, word};
use super::who::{Target, Who};
use super::words::{Parsed, Words};
use super::{Answer, Entry, Ready, Source, done, refuse};
use crate::v774::session::{Output, SessionError};

pub(super) const ENTRIES: &[Entry] = &[
    Entry {
        names: &["say"],
        everybody: false,
        tree: |name| word(name, false, vec![message("message")]),
        read: say,
    },
    Entry {
        names: &["me"],
        everybody: true,
        tree: |name| word(name, false, vec![message("action")]),
        read: me,
    },
    Entry {
        names: &["msg", "tell", "w"],
        everybody: true,
        tree: |name| word(name, false, vec![players(false, vec![message("message")])]),
        read: whisper,
    },
    Entry {
        names: &["teammsg", "tm"],
        everybody: true,
        tree: |name| word(name, false, vec![message("message")]),
        read: tell_team,
    },
];

fn say(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    Ok(to_everybody(Way::Say, words.rest()?.into()))
}

fn me(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    Ok(to_everybody(Way::Emote, words.rest()?.into()))
}

fn to_everybody(way: Way, text: String) -> Ready {
    Box::new(move |state, source, out| {
        state.tell_everybody(way, &said(source, &text, out));
        done(Vec::new())
    })
}

fn whisper(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let who = words.players()?;
    let text: String = words.rest()?.into();
    Ok(Box::new(move |state, source, out| {
        state.whisper(source, &who, &text, out)
    }))
}

fn tell_team(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    words.rest()?;
    // Nobody is on a team here.
    Ok(Box::new(|_, _, _| {
        Ok(Err(refuse("commands.teammsg.failed.noteam", Vec::new())))
    }))
}

fn said<'a>(source: &Source, text: &'a str, out: &Output) -> Said<'a> {
    Said {
        sender: source.player,
        text,
        bare: out.bare_command,
    }
}

impl State {
    fn whisper(
        &mut self,
        source: &Source,
        who: &Who,
        text: &str,
        out: &Output,
    ) -> Result<Answer, SessionError> {
        let Ok(found) = self.found(source, who) else {
            let key = "argument.entity.notfound.player";
            return Ok(Err(refuse(key, Vec::new())));
        };
        let said = said(source, text, out);
        for target in found {
            if let Target::Player(receiver) = target {
                let name = self.name_of(target);
                self.tell(source.player, Way::WhisperOfYours, Some(name), &said);
                self.tell(receiver, Way::WhisperToYou, None, &said);
            }
        }
        done(Vec::new())
    }
}
