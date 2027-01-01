//! Runs what a player typed. The answers are the ones of the real server
//! (`1.21.11-own-commands`).

use mako_protocol::Packet;
use mako_protocol::v774::hud::clientbound::ChangeDifficulty;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::slot::Slot;
use mako_world_v774::{AIR, ItemEntry};

use super::super::commands::{
    self, Clock, Command, Instead, Names, Place, Refusal, Sky, Who, compound, parse, string, text,
    tr, who_it_is,
};
use super::super::mobs::{Difficulty, Mob};
use super::super::session::{Output, Phase, PlayerMode, Session, SessionError};
use super::super::world::ServerWorld;
use super::State;
use super::chat::{Said, Way};
use crate::save::GameMode;

const TICKS_PER_DAY: i64 = 24_000;
/// `/give` hands over at most this many full stacks (recorded: 6400 of stone).
const MAX_GIVEN_STACKS: i32 = 100;
const CLOCK_WRAP: i64 = 1 << 31;

pub(super) type Answer = Result<Vec<Nbt>, Refusal>;

pub(super) fn refuse(key: &str, with: Vec<Nbt>) -> Refusal {
    Refusal {
        reason: tr(key, with),
        at: None,
    }
}

fn mode_name(mode: PlayerMode) -> Nbt {
    tr(&format!("gameMode.{}", mode.name()), Vec::new())
}

fn difficulty_name(difficulty: Difficulty) -> Nbt {
    let key = format!("options.difficulty.{}", difficulty.name());
    tr(&key, Vec::new())
}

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

fn item_name(item: &ItemEntry) -> Nbt {
    let key = item
        .components
        .get("minecraft:item_name")
        .and_then(|name| name.get("translate"))
        .and_then(|key| key.as_str());
    tr(key.unwrap_or(&item.name), Vec::new())
}

fn said<'a>(sender: u64, text: &'a str, out: &Output) -> Said<'a> {
    Said {
        sender,
        text,
        bare: out.bare_command,
    }
}

/// Whom a command found.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    Player(u64),
    Mob(i32),
}

impl State {
    pub(super) fn set_difficulty(&mut self, difficulty: Difficulty) {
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

    /// Runs a typed command and answers the player `id` in the chat.
    pub(super) fn run_command(
        &mut self,
        id: u64,
        typed: &str,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let parsed = {
            let names = Names {
                item: &|name| self.config.items.index(name).is_some(),
                blocks: &self.config.blocks,
            };
            let allowed = self
                .peers
                .get(&id)
                .is_some_and(|peer| peer.session.may_command());
            parse(typed, &names, allowed)
        };
        let answer = match parsed {
            Ok(command) => self.execute(id, command, out)?,
            Err(refusal) => Err(refusal),
        };
        let lines = answer.unwrap_or_else(|refusal| commands::refusal_lines(typed, &refusal));
        for content in lines {
            out.send(&play_cb::SystemChat {
                content,
                action_bar: false,
            })?;
        }
        Ok(())
    }

    fn found(&self, id: u64, who: &Who) -> Result<Vec<Target>, Refusal> {
        let playing = |peer: &super::Peer| peer.session.phase() == Phase::Play;
        let players = || {
            self.peers
                .iter()
                .filter(|(_, peer)| playing(peer))
                .map(|(id, _)| Target::Player(*id))
        };
        let (found, key): (Vec<Target>, _) = match who {
            Who::Own => (vec![Target::Player(id)], ""),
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

    fn name_of(&self, target: Target) -> Nbt {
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
    fn each_player(
        &mut self,
        id: u64,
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
            if who == id {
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
    fn about(&self, key: &str, mut with: Vec<Nbt>, targets: &[Target]) -> Nbt {
        if let [one] = targets {
            with.push(self.name_of(*one));
            return tr(&format!("{key}.single"), with);
        }
        with.push(Nbt::Int(targets.len() as i32));
        tr(&format!("{key}.multiple"), with)
    }

    fn execute(
        &mut self,
        id: u64,
        command: Command,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        macro_rules! find {
            ($who:expr) => {
                match self.found(id, $who) {
                    Ok(found) => found,
                    Err(refusal) => return Ok(Err(refusal)),
                }
            };
        }
        let one = |line: Nbt| Ok(Ok(vec![line]));
        match command {
            Command::GameMode(mode, who) => {
                let found = find!(&who);
                let changed = self.each_player(id, &found, out, |session, _, out| {
                    if session.mode() == mode {
                        return Ok(false);
                    }
                    session.change_mode(mode, out)?;
                    Ok(true)
                })?;
                let line = |target: &Target| {
                    if *target == Target::Player(id) {
                        tr("commands.gamemode.success.self", vec![mode_name(mode)])
                    } else {
                        let with = vec![self.name_of(*target), mode_name(mode)];
                        tr("commands.gamemode.success.other", with)
                    }
                };
                Ok(Ok(changed.iter().map(line).collect()))
            }
            Command::DefaultGameMode(mode) => {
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
            Command::Difficulty(None) => {
                let with = vec![difficulty_name(self.mobs.difficulty())];
                one(tr("commands.difficulty.query", with))
            }
            Command::Difficulty(Some(level)) => {
                if level == self.mobs.difficulty() {
                    let with = vec![Nbt::String(level.name().into())];
                    return Ok(Err(refuse("commands.difficulty.failure", with)));
                }
                self.set_difficulty(level);
                let with = vec![difficulty_name(level)];
                one(tr("commands.difficulty.success", with))
            }
            Command::TimeSet(time) => self.new_time(time),
            Command::TimeAdd(ticks) => {
                self.put_clock(self.time_of_day.saturating_add(ticks));
                // The answer is the time of the day here, not the whole time (recorded).
                let shown = Nbt::Int((self.time_of_day % TICKS_PER_DAY) as i32);
                one(tr("commands.time.set", vec![shown]))
            }
            Command::TimeQuery(clock) => {
                let value = match clock {
                    Clock::Day => (self.time_of_day / TICKS_PER_DAY) % CLOCK_WRAP,
                    Clock::Daytime => self.time_of_day % TICKS_PER_DAY,
                    Clock::Gametime => self.world_age % CLOCK_WRAP,
                };
                one(tr("commands.time.query", vec![Nbt::Int(value as i32)]))
            }
            Command::Weather(sky, ticks) => {
                self.weather
                    .set(sky != Sky::Clear, sky == Sky::Thunder, ticks);
                let name = match sky {
                    Sky::Clear => "clear",
                    Sky::Rain => "rain",
                    Sky::Thunder => "thunder",
                };
                one(tr(&format!("commands.weather.set.{name}"), Vec::new()))
            }
            Command::Give(who, item, count) => {
                let found = find!(&who);
                Ok(self.give(id, &found, &item, count, out)?)
            }
            Command::Clear(who, item, most) => {
                let found = find!(&who);
                let item = item
                    .and_then(|name| self.config.items.index(&name))
                    .map(i32::from);
                let mut taken = 0;
                self.each_player(id, &found, out, |session, _, out| {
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
            Command::AddExperience {
                who,
                amount,
                levels,
            } => {
                let found = find!(&who);
                self.each_player(id, &found, out, |session, _, out| {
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
            Command::SetExperience {
                who,
                amount,
                levels,
            } => {
                let found = find!(&who);
                let done = self.each_player(id, &found, out, |session, _, out| {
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
            Command::QueryExperience { who, levels } => {
                let found = find!(&who);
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
            Command::Teleport(who, place, look) => {
                let found = find!(&who);
                let position = self.resolve(id, place);
                let look = look.map(|look| {
                    let (yaw, pitch) = self.peers.get(&id).map_or((0.0, 0.0), |peer| {
                        (peer.session.yaw(), peer.session.pitch())
                    });
                    [
                        look[0].from(f64::from(yaw)) as f32,
                        look[1].from(f64::from(pitch)) as f32,
                    ]
                });
                let moved = self.put(id, &found, position, look, out)?;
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
            Command::TeleportTo(who, to) => {
                let found = find!(&who);
                let goal = find!(&to);
                let [goal] = goal[..] else {
                    return Ok(Err(refuse("argument.entity.toomany", Vec::new())));
                };
                let (position, look) = match goal {
                    Target::Player(player) => {
                        self.peers.get(&player).map_or(([0.0; 3], None), |peer| {
                            let look = [peer.session.yaw(), peer.session.pitch()];
                            (peer.session.position(), Some(look))
                        })
                    }
                    Target::Mob(mob) => self
                        .mobs
                        .get(mob)
                        .map_or(([0.0; 3], None), |mob| (mob.position, None)),
                };
                let moved = self.put(id, &found, position, look, out)?;
                let goal = self.name_of(goal);
                if let [target] = moved[..] {
                    let with = vec![self.name_of(target), goal];
                    return one(tr("commands.teleport.success.entity.single", with));
                }
                let with = vec![Nbt::Int(moved.len() as i32), goal];
                one(tr("commands.teleport.success.entity.multiple", with))
            }
            Command::Kill(who) => {
                let found = find!(&who);
                let line = self.about("commands.kill.success", Vec::new(), &found);
                self.each_player(id, &found, out, |session, _, out| {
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
            Command::SetBlock(place, block, instead) => {
                let at = self.resolve(id, place).map(|v| v.floor() as i32);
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
                    let held = self.empty(pos);
                    if let Some(peer) = self.peers.get_mut(&id) {
                        peer.session.break_open(before, held, pos, out)?;
                    }
                }
                self.set_block(pos, block.state);
                let with = at.map(Nbt::Int).to_vec();
                one(tr("commands.setblock.success", with))
            }
            Command::Fill(fill) => self.fill(id, &fill, out),
            Command::Summon(kind, place) => {
                if self.mobs.difficulty() == Difficulty::Peaceful && kind.hostile() {
                    let key = "commands.summon.failed.peaceful";
                    return Ok(Err(refuse(key, Vec::new())));
                }
                let place = place.map_or_else(|| self.here(id), |place| self.resolve(id, place));
                let (mob, payloads) = self.mobs.spawn(kind, place, 0.0);
                self.broadcast(&payloads);
                let with = vec![self.name_of(Target::Mob(mob))];
                one(tr("commands.summon.success", with))
            }
            Command::Seed => {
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
            Command::Say(text) => {
                self.tell_everybody(Way::Say, &said(id, &text, out));
                Ok(Ok(Vec::new()))
            }
            Command::Me(text) => {
                self.tell_everybody(Way::Emote, &said(id, &text, out));
                Ok(Ok(Vec::new()))
            }
            Command::Whisper(who, text) => {
                let Ok(found) = self.found(id, &who) else {
                    let key = "argument.entity.notfound.player";
                    return Ok(Err(refuse(key, Vec::new())));
                };
                let said = said(id, &text, out);
                for target in found {
                    if let Target::Player(receiver) = target {
                        let name = self.name_of(target);
                        self.tell(id, Way::WhisperOfYours, Some(name), &said);
                        self.tell(receiver, Way::WhisperToYou, None, &said);
                    }
                }
                Ok(Ok(Vec::new()))
            }
            // Nobody is on a team here.
            Command::TellTeam => Ok(Err(refuse("commands.teammsg.failed.noteam", Vec::new()))),
            Command::List => {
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
        }
    }

    fn put_clock(&mut self, time: i64) {
        self.time_of_day = time;
        if let Ok(payload) = (play_cb::UpdateTime {
            world_age: self.world_age,
            time_of_day: self.time_of_day,
            tick_day_time: true,
        })
        .encode()
        {
            self.broadcast(&[payload]);
        }
    }

    fn new_time(&mut self, time: i64) -> Result<Answer, SessionError> {
        self.put_clock(time);
        let shown = Nbt::Int(time.min(i64::from(i32::MAX)) as i32);
        Ok(Ok(vec![tr("commands.time.set", vec![shown])]))
    }

    fn here(&self, id: u64) -> [f64; 3] {
        self.peers
            .get(&id)
            .map_or([0.0; 3], |peer| peer.session.position())
    }

    pub(super) fn resolve(&self, id: u64, place: Place) -> [f64; 3] {
        let here = self.here(id);
        std::array::from_fn(|axis| place[axis].from(here[axis]))
    }

    /// Moves everybody found; the mobs go there too.
    fn put(
        &mut self,
        id: u64,
        found: &[Target],
        position: [f64; 3],
        look: Option<[f32; 2]>,
        out: &mut Output,
    ) -> Result<Vec<Target>, SessionError> {
        self.each_player(id, found, out, |session, world, out| {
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

    fn give(
        &mut self,
        id: u64,
        found: &[Target],
        name: &str,
        count: i32,
        out: &mut Output,
    ) -> Result<Answer, SessionError> {
        let items = self.config.items.clone();
        let Some((index, entry)) = items.index(name).zip(items.by_name(name)) else {
            return Ok(Err(refuse("argument.item.id.invalid", vec![text(name)])));
        };
        let shown = Nbt::Compound(vec![
            ("text".into(), string("")),
            ("extra".into(), Nbt::List(vec![item_name(entry)])),
        ]);
        let mut shown = tr("chat.square_brackets", vec![shown]);
        if let Nbt::Compound(entries) = &mut shown {
            entries.push(("color".into(), string("white")));
            let hover = vec![
                ("action".into(), string("show_item")),
                ("id".into(), string(name)),
                ("count".into(), Nbt::Int(1)),
            ];
            entries.push(("hover_event".into(), Nbt::Compound(hover)));
        }
        let stack = entry.max_stack_size.max(1);
        let most = stack.saturating_mul(MAX_GIVEN_STACKS);
        if count > most {
            let with = vec![Nbt::Int(most), shown];
            return Ok(Err(refuse("commands.give.failed.toomanyitems", with)));
        }
        self.each_player(id, found, out, |session, _, out| {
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
        Ok(Ok(vec![self.about("commands.give.success", with, found)]))
    }
}
