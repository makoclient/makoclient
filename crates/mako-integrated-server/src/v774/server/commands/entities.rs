//! `/summon` and `/kill`.

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::CommandProperties;

use super::super::State;
use super::node::{Node, argument, parser, word};
use super::place::Place;
use super::who::{Target, Who, find};
use super::words::{Parsed, Words, full, wrong};
use super::{Answer, Entry, Ready, Source, one, refuse};
use crate::v774::commands::tr;
use crate::v774::mobs::{Difficulty, MobKind};
use crate::v774::session::{Output, SessionError};

pub(super) const ENTRIES: &[Entry] = &[
    Entry {
        names: &["summon"],
        everybody: false,
        tree: summon_tree,
        read: summon,
    },
    Entry {
        names: &["kill"],
        everybody: false,
        tree: kill_tree,
        read: kill,
    },
];

fn summon_tree(name: &'static str) -> Node {
    use CommandProperties as P;
    let place = argument("pos", parser::VEC3, P::None, true, Vec::new());
    let kinds = P::Registry("minecraft:entity_type".into());
    let entity = argument("entity", parser::RESOURCE, kinds, true, vec![place]);
    word(name, false, vec![entity])
}

fn kill_tree(name: &'static str) -> Node {
    let any = CommandProperties::Entity(0);
    let targets = argument("targets", parser::ENTITY, any, true, Vec::new());
    word(name, true, vec![targets])
}

fn summon(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let (_, word) = words.need()?;
    let name = full(word);
    let kind = MobKind::ALL.into_iter().find(|kind| kind.name() == name);
    let Some(kind) = kind else {
        let with = vec![
            Nbt::String(name),
            Nbt::String("minecraft:entity_type".into()),
        ];
        return Err(wrong("argument.resource.not_found", with, words.end));
    };
    let place = match words.peek() {
        Some(_) => Some(words.place(false)?),
        None => None,
    };
    Ok(Box::new(move |state, source, _| {
        state.summon(source, kind, place)
    }))
}

fn kill(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let who = words.who_or_self()?;
    Ok(Box::new(move |state, source, out| {
        state.kill(source, &who, out)
    }))
}

impl State {
    fn summon(
        &mut self,
        source: &Source,
        kind: MobKind,
        place: Option<Place>,
    ) -> Result<Answer, SessionError> {
        if self.mobs.difficulty() == Difficulty::Peaceful && kind.hostile() {
            let key = "commands.summon.failed.peaceful";
            return Ok(Err(refuse(key, Vec::new())));
        }
        let place = place.map_or_else(|| source.here(self), |place| self.resolve(source, place));
        let (mob, payloads) = self.mobs.spawn(kind, place, 0.0);
        self.broadcast(&payloads);
        let with = vec![self.name_of(Target::Mob(mob))];
        one(tr("commands.summon.success", with))
    }

    fn kill(
        &mut self,
        source: &Source,
        who: &Who,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        let line = self.about("commands.kill.success", Vec::new(), &found);
        self.each_player(source, &found, out, |session, _, out| {
            session.end(out)?;
            Ok(true)
        })?;
        for target in found {
            if let Target::Mob(mob) = target {
                let ended = self.mobs.end(mob);
                self.apply_mob_output(ended);
            }
        }
        one(line)
    }
}
