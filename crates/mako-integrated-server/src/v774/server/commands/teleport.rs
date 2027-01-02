//! `/teleport` and `/tp`.

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::CommandProperties;

use super::super::State;
use super::node::{Node, ONE, argument, parser, word};
use super::place::{Coordinate, Place};
use super::who::{Target, Who, find};
use super::words::{Parsed, Words};
use super::{Answer, Entry, Ready, Source, one, refuse};
use crate::v774::commands::tr;
use crate::v774::session::{Output, SessionError};

pub(super) const ENTRIES: &[Entry] = &[Entry {
    names: &["tp", "teleport"],
    everybody: false,
    tree,
    read,
}];

fn tree(name: &'static str) -> Node {
    use CommandProperties as P;
    let location = |children| argument("location", parser::VEC3, P::None, true, children);
    let rotation = argument("rotation", parser::ROTATION, P::None, true, Vec::new());
    let one = || {
        argument(
            "destination",
            parser::ENTITY,
            P::Entity(ONE),
            true,
            Vec::new(),
        )
    };
    let goals = vec![one(), location(vec![rotation])];
    let targets = argument("targets", parser::ENTITY, P::Entity(0), false, goals);
    word(name, false, vec![one(), location(Vec::new()), targets])
}

fn read(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let place_next = |words: &Words<'_>| {
        words
            .peek()
            .is_some_and(|word| word.starts_with(|c: char| c.is_ascii_digit() || "~-.".contains(c)))
    };
    if place_next(words) {
        let place = words.place(false)?;
        return Ok(to_place(Who::Own, place, None));
    }
    let who = words.who()?;
    if words.peek().is_none() {
        return Ok(to_entity(Who::Own, who));
    }
    if !place_next(words) {
        return Ok(to_entity(who, words.who()?));
    }
    let place = words.place(false)?;
    let look = match words.peek() {
        Some(_) => Some([words.coordinate(false)?, words.coordinate(false)?]),
        None => None,
    };
    Ok(to_place(who, place, look))
}

fn to_place(who: Who, place: Place, look: Option<[Coordinate; 2]>) -> Ready {
    Box::new(move |state, source, out| state.teleport(source, &who, place, look, out))
}

fn to_entity(who: Who, to: Who) -> Ready {
    Box::new(move |state, source, out| state.teleport_to(source, &who, &to, out))
}

impl State {
    fn teleport(
        &mut self,
        source: &Source,
        who: &Who,
        place: Place,
        look: Option<[Coordinate; 2]>,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        let position = self.resolve(source, place);
        let look = look.map(|look| {
            let (yaw, pitch) = source.look(self);
            [
                look[0].from(f64::from(yaw)) as f32,
                look[1].from(f64::from(pitch)) as f32,
            ]
        });
        let moved = self.put(source, &found, position, look, out)?;
        let shown = position.map(|v| Nbt::String(format!("{v:.6}")));
        if let [target] = moved[..] {
            let mut with = vec![self.name_of(target)];
            with.extend(shown);
            let key = "commands.teleport.success.location.single";
            return one(tr(key, with));
        }
        let mut with = vec![Nbt::Int(moved.len() as i32)];
        with.extend(shown);
        one(tr("commands.teleport.success.location.multiple", with))
    }

    fn teleport_to(
        &mut self,
        source: &Source,
        who: &Who,
        to: &Who,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let found = find!(self, source, who);
        let goal = find!(self, source, to);
        let [goal] = goal[..] else {
            return Ok(Err(refuse("argument.entity.toomany", Vec::new())));
        };
        let (position, look) = match goal {
            Target::Player(player) => self.peers.get(&player).map_or(([0.0; 3], None), |peer| {
                let look = [peer.session.yaw(), peer.session.pitch()];
                (peer.session.position(), Some(look))
            }),
            Target::Mob(mob) => self
                .mobs
                .get(mob)
                .map_or(([0.0; 3], None), |mob| (mob.position, None)),
        };
        let moved = self.put(source, &found, position, look, out)?;
        let goal = self.name_of(goal);
        if let [target] = moved[..] {
            let with = vec![self.name_of(target), goal];
            return one(tr("commands.teleport.success.entity.single", with));
        }
        let with = vec![Nbt::Int(moved.len() as i32), goal];
        one(tr("commands.teleport.success.entity.multiple", with))
    }

    /// Moves everybody found; the mobs go there too.
    fn put(
        &mut self,
        source: &Source,
        found: &[Target],
        position: [f64; 3],
        look: Option<[f32; 2]>,
        out: &mut Output,
    ) -> Result<Vec<Target>, SessionError> {
        self.each_player(source, found, out, |session, world, out| {
            session.put_at(position, look, world, out)?;
            Ok(true)
        })?;
        for target in found {
            if let Target::Mob(mob) = target {
                self.mobs.put(*mob, position);
            }
        }
        Ok(found.to_vec())
    }
}
