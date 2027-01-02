//! `/time` and `/weather`.

use mako_protocol::Packet;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::CommandProperties;
use mako_protocol::v774::play::clientbound as play_cb;

use super::super::State;
use super::node::{Node, argument, leaves, parser, word};
use super::words::{Parsed, TICKS_PER_DAY, Words, unknown_word};
use super::{Answer, Entry, Ready, one};
use crate::v774::commands::{Sky, tr};
use crate::v774::session::SessionError;

const CLOCK_WRAP: i64 = 1 << 31;

pub(super) const ENTRIES: &[Entry] = &[
    Entry {
        names: &["time"],
        everybody: false,
        tree: time_tree,
        read: time,
    },
    Entry {
        names: &["weather"],
        everybody: false,
        tree: weather_tree,
        read: weather,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clock {
    Day,
    Daytime,
    Gametime,
}

fn ticks(name: &'static str, low: i32) -> Node {
    let low = CommandProperties::Time(low);
    argument(name, parser::TIME, low, true, Vec::new())
}

fn time_tree(name: &'static str) -> Node {
    let mut set = leaves(&["day", "midnight", "night", "noon"]);
    set.push(ticks("time", 0));
    word(
        name,
        false,
        vec![
            word("add", false, vec![ticks("time", 0)]),
            word("query", false, leaves(&["day", "daytime", "gametime"])),
            word("set", false, set),
        ],
    )
}

fn weather_tree(name: &'static str) -> Node {
    let sky = |name| word(name, true, vec![ticks("duration", 1)]);
    word(name, false, vec![sky("clear"), sky("rain"), sky("thunder")])
}

fn time(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    match words.need()? {
        (_, "set") => {
            let named = match words.peek() {
                Some("day") => Some(1000),
                Some("noon") => Some(6000),
                Some("night") => Some(13_000),
                Some("midnight") => Some(18_000),
                _ => None,
            };
            let time = match named {
                Some(time) => {
                    words.take();
                    time
                }
                None => words.ticks(0)?,
            };
            Ok(Box::new(move |state, _, _| state.new_time(time)))
        }
        (_, "add") => {
            let ticks = words.ticks(0)?;
            Ok(Box::new(move |state, _, _| state.more_time(ticks)))
        }
        (_, "query") => {
            let clock = match words.need()? {
                (_, "day") => Clock::Day,
                (_, "daytime") => Clock::Daytime,
                (_, "gametime") => Clock::Gametime,
                (at, _) => return unknown_word(at),
            };
            Ok(Box::new(move |state, _, _| state.what_time(clock)))
        }
        (at, _) => unknown_word(at),
    }
}

fn weather(words: &mut Words<'_>, _: &State) -> Parsed<Ready> {
    let sky = match words.need()? {
        (_, "clear") => Sky::Clear,
        (_, "rain") => Sky::Rain,
        (_, "thunder") => Sky::Thunder,
        (at, _) => return unknown_word(at),
    };
    let ticks = match words.peek() {
        Some(_) => Some(words.ticks(1)?.min(1_000_000) as u32),
        None => None,
    };
    Ok(Box::new(move |state, _, _| state.new_weather(sky, ticks)))
}

impl State {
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
        one(tr("commands.time.set", vec![shown]))
    }

    fn more_time(&mut self, ticks: i64) -> Result<Answer, SessionError> {
        self.put_clock(self.time_of_day.saturating_add(ticks));
        // The answer is the time of the day here, not the whole time (recorded).
        let shown = Nbt::Int((self.time_of_day % TICKS_PER_DAY) as i32);
        one(tr("commands.time.set", vec![shown]))
    }

    fn what_time(&self, clock: Clock) -> Result<Answer, SessionError> {
        let value = match clock {
            Clock::Day => (self.time_of_day / TICKS_PER_DAY) % CLOCK_WRAP,
            Clock::Daytime => self.time_of_day % TICKS_PER_DAY,
            Clock::Gametime => self.world_age % CLOCK_WRAP,
        };
        one(tr("commands.time.query", vec![Nbt::Int(value as i32)]))
    }

    fn new_weather(&mut self, sky: Sky, ticks: Option<u32>) -> Result<Answer, SessionError> {
        self.weather
            .set(sky != Sky::Clear, sky == Sky::Thunder, ticks);
        let name = match sky {
            Sky::Clear => "clear",
            Sky::Rain => "rain",
            Sky::Thunder => "thunder",
        };
        one(tr(&format!("commands.weather.set.{name}"), Vec::new()))
    }
}
