//! Whom a command is for.

use mako_protocol::v774::nbt::Nbt;

use super::super::{Peer, State};
use super::words::{Parsed, Refusal, Words, full, wrong};
use super::{Source, refuse};
use crate::v774::commands::{compound, string, text, tr, who_it_is};
use crate::v774::mobs::Mob;
use crate::v774::session::{Output, Phase, Session, SessionError};
use crate::v774::world::ServerWorld;

/// Whom a command is for.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Who {
    Own,
    AllPlayers,
    Named(String),
    /// `@e`, of one kind or of all.
    Entities(Option<String>),
}

/// Whom a command found.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Player(u64),
    Mob(i32),
}

/// Whom `$who` means, or the answer that there is nobody.
macro_rules! find {
    ($state:expr, $source:expr, $who:expr) => {
        match $state.found($source, $who) {
            Ok(found) => found,
            Err(refusal) => return Ok(Err(refusal)),
        }
    };
}
pub(super) use find;

fn mob_name(mob: &Mob) -> Nbt {
    let kind = mob.kind.name();
    let key = format!("entity.{}", kind.replace(':', "."));
    let uuid = format!("{:032x}", mob.uuid());
    let parts = [0..8, 8..12, 12..16, 16..20, 20..32].map(|part| &uuid[part]);
    compound(vec![
        ("translate", string(&key)),
        ("insertion", string(&parts.join("-"))),
        (
            "hover_event",
            who_it_is(kind, tr(&key, Vec::new()), mob.uuid()),
        ),
    ])
}

impl Words<'_> {
    pub(super) fn who(&mut self) -> Parsed<Who> {
        let (at, word) = self.need()?;
        let Some(selector) = word.strip_prefix('@') else {
            let name = word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            return if name && word.len() <= 16 {
                Ok(Who::Named(word.into()))
            } else {
                Err(wrong("argument.entity.invalid", Vec::new(), at))
            };
        };
        if !self.selectors {
            let key = "argument.entity.selector.not_allowed";
            return Err(wrong(key, Vec::new(), at));
        }
        match selector {
            "" => Err(wrong(
                "argument.entity.selector.missing",
                Vec::new(),
                self.end,
            )),
            // One player: the nearest and a random one are the player themself.
            "s" | "p" | "r" => Ok(Who::Own),
            "a" => Ok(Who::AllPlayers),
            "e" => Ok(Who::Entities(None)),
            _ => {
                let kind = selector
                    .strip_prefix("e[type=")
                    .and_then(|rest| rest.strip_suffix(']'));
                if let Some(kind) = kind.filter(|kind| !kind.contains([',', '=', '!'])) {
                    return Ok(Who::Entities(Some(full(kind))));
                }
                if let Some(options) = selector.find('[') {
                    let name = selector[options + 1..].split(['=', ']']).next();
                    let with = vec![Nbt::String(name.unwrap_or("").into())];
                    return Err(wrong(
                        "argument.entity.options.unknown",
                        with,
                        at + options + 2,
                    ));
                }
                let with = vec![Nbt::String(word.into())];
                Err(wrong("argument.entity.selector.unknown", with, at))
            }
        }
    }

    pub(super) fn who_or_self(&mut self) -> Parsed<Who> {
        if self.peek().is_some() {
            self.who()
        } else {
            Ok(Who::Own)
        }
    }

    pub(super) fn players(&mut self) -> Parsed<Who> {
        let at = self.at;
        match self.who()? {
            Who::Entities(_) => Err(wrong("argument.player.entities", Vec::new(), at)),
            who => Ok(who),
        }
    }
}

impl State {
    pub(super) fn found(&self, source: &Source, who: &Who) -> Result<Vec<Target>, Refusal> {
        let playing = |peer: &Peer| peer.session.phase() == Phase::Play;
        let players = || {
            self.peers
                .iter()
                .filter(|(_, peer)| playing(peer))
                .map(|(id, _)| Target::Player(*id))
        };
        let (found, key): (Vec<Target>, _) = match who {
            Who::Own => (vec![Target::Player(source.player)], ""),
            Who::AllPlayers => (players().collect(), "argument.entity.notfound.player"),
            Who::Named(name) => {
                let named = self.peers.iter().filter(|(_, peer)| {
                    playing(peer) && peer.session.name().eq_ignore_ascii_case(name)
                });
                (
                    named.map(|(id, _)| Target::Player(*id)).collect(),
                    "argument.entity.notfound.entity",
                )
            }
            Who::Entities(kind) => {
                let wanted = |name: &str| kind.as_deref().is_none_or(|kind| kind == name);
                let mobs = self
                    .mobs
                    .iter()
                    .filter(|mob| !mob.is_dead() && wanted(mob.kind.name()))
                    .map(|mob| Target::Mob(mob.id));
                let players = players().filter(|_| wanted("minecraft:player"));
                (
                    players.chain(mobs).collect(),
                    "argument.entity.notfound.entity",
                )
            }
        };
        if found.is_empty() {
            return Err(refuse(key, Vec::new()));
        }
        Ok(found)
    }

    pub(super) fn name_of(&self, target: Target) -> Nbt {
        match target {
            Target::Player(id) => self
                .peers
                .get(&id)
                .map_or_else(|| text(""), |peer| peer.session.chat_name()),
            Target::Mob(id) => self.mobs.get(id).map_or_else(|| text(""), mob_name),
        }
    }

    /// Does something to every player found. The one who typed gets the packets together with
    /// the answer, the others at once.
    pub(super) fn each_player(
        &mut self,
        source: &Source,
        found: &[Target],
        out: &mut Output,
        mut act: impl FnMut(&mut Session, &mut ServerWorld, &mut Output) -> Result<bool, SessionError>,
    ) -> Result<Vec<Target>, SessionError> {
        let mut done = Vec::new();
        for target in found {
            let Target::Player(who) = *target else {
                continue;
            };
            let Some(peer) = self.peers.get_mut(&who) else {
                continue;
            };
            if who == source.player {
                if act(&mut peer.session, &mut self.world, out)? {
                    done.push(*target);
                }
                continue;
            }
            let mut other = Output::default();
            if act(&mut peer.session, &mut self.world, &mut other)? {
                done.push(*target);
            }
            for payload in other.own {
                let _ = peer.tx.send(payload);
            }
            out.broadcast.extend(other.broadcast);
            out.drops.extend(other.drops);
        }
        Ok(done)
    }

    /// The answer about one target or several: `<key>.single` with its name, `<key>.multiple`
    /// with how many.
    pub(super) fn about(&self, key: &str, mut with: Vec<Nbt>, targets: &[Target]) -> Nbt {
        if let [one] = targets {
            with.push(self.name_of(*one));
            return tr(&format!("{key}.single"), with);
        }
        with.push(Nbt::Int(targets.len() as i32));
        tr(&format!("{key}.multiple"), with)
    }
}
