//! Reads what the recorder's `block_log` wrote: everything that happened to the blocks of a box on the real
//! 1.21.11 server, in order (format: `tools/oracle-1211/README.md`, "Block log").

use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;

use serde_json::Value;

pub type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
pub type Pos = [i32; 3];
/// Every block of the box that is not air, by its place. States are written without `minecraft:`.
pub type Blocks = BTreeMap<Pos, String>;

pub const AIR: &str = "air";

#[derive(Debug)]
pub struct BlockLog {
    /// The lowest and the highest corner.
    pub area: [Pos; 2],
    pub ticks: u32,
    /// The updates that changed nothing are in it too.
    pub updates: bool,
    pub start: Blocks,
    pub end: Blocks,
    pub entries: Vec<Entry>,
}

#[derive(Debug)]
pub struct Entry {
    /// The server tick it happened in, or after when it is not inside a `Tick`. The first one is 1; 0 is before it.
    pub tick: u32,
    /// The entry it happened in: what caused it.
    pub inside: Option<usize>,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// The world's own tick. What is outside came from commands or the player.
    Tick,
    Command(String),
    BlockEntities,
    Entity(String),
    Set(Set),
    /// A block was set to what it already was, and something followed.
    Same {
        pos: Pos,
        state: String,
        flags: u32,
    },
    /// Somebody asked for a scheduled tick. `waits`: one was already waiting, and that one stays.
    Ask {
        timer: Timer,
        delay: i64,
        priority: String,
        waits: bool,
    },
    Run(Timer),
    Random(Timer),
    AskEvent(BlockEvent),
    Event {
        event: BlockEvent,
        refused: bool,
    },
    /// A neighbour update: `from` is the block named in it.
    Update {
        pos: Pos,
        from: String,
    },
    /// A shape update from the neighbour on `side`, with the state the block then wants to have.
    Shape {
        pos: Pos,
        side: String,
        becomes: Option<String>,
    },
    Spawn {
        pos: Pos,
        entity: String,
        item: Option<(String, u32)>,
    },
    LevelEvent {
        pos: Pos,
        kind: i32,
        data: i32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    pub pos: Pos,
    pub old: String,
    pub new: String,
    /// The third argument of the call, also when it went straight to the chunk.
    pub flags: u32,
    pub refused: bool,
    /// The change went straight to the chunk.
    pub chunk: bool,
}

/// What a scheduled or random tick is for. The server is asked for those of blocks and of fluids separately.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timer {
    pub fluid: bool,
    pub pos: Pos,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEvent {
    pub pos: Pos,
    pub block: String,
    pub data: [i32; 2],
}

pub fn recording(scene: &str) -> Result<BlockLog> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-block-changes")
        .join(format!("{scene}.block-log.json"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let log = BlockLog::parse(&text).map_err(|e| format!("{scene}: {e}"))?;
    log.check().map_err(|e| format!("{scene}: {e}"))?;
    Ok(log)
}

impl BlockLog {
    pub fn parse(text: &str) -> Result<Self> {
        let json: Value = serde_json::from_str(text)?;
        if json["version"] != "1.21.11" {
            return Err("not a block log of 1.21.11".into());
        }
        let corners: Vec<i32> = serde_json::from_value(json["box"].clone())?;
        let [x0, y0, z0, x1, y1, z1] = corners[..] else {
            return Err("box".into());
        };
        let lines: Vec<String> = serde_json::from_value(json["log"].clone())?;
        Ok(Self {
            area: [[x0, y0, z0], [x1, y1, z1]],
            ticks: serde_json::from_value(json["ticks"].clone())?,
            updates: json["updates"].as_bool().ok_or("updates")?,
            start: blocks(&json["start"])?,
            end: blocks(&json["end"])?,
            entries: entries(&lines)?,
        })
    }

    /// Plays the changes from `start`: each has to find the state it replaces, and `end` has to come out.
    pub fn check(&self) -> Result {
        let mut now = self.start.clone();
        for (tick, set) in self.changes() {
            if state_at(&now, set.pos) != set.old {
                return Err(format!("tick {tick}: {:?} was not {}", set.pos, set.old).into());
            }
            put(&mut now, set);
        }
        if now != self.end {
            return Err("the changes do not lead to the last blocks".into());
        }
        Ok(())
    }

    pub fn holds(&self, pos: Pos) -> bool {
        let [low, high] = self.area;
        (0..3).all(|i| (low[i]..=high[i]).contains(&pos[i]))
    }

    /// Every change in the box in order, with its tick. A change outside it is only in `entries`, as a cause.
    pub fn changes(&self) -> impl Iterator<Item = (u32, &Set)> {
        self.entries.iter().filter_map(|entry| match &entry.what {
            What::Set(set) if !set.refused && self.holds(set.pos) => Some((entry.tick, set)),
            _ => None,
        })
    }

    /// The blocks after everything that carries this tick's number.
    pub fn blocks_after(&self, tick: u32) -> Blocks {
        let mut now = self.start.clone();
        for (_, set) in self.changes().take_while(|(at, _)| *at <= tick) {
            put(&mut now, set);
        }
        now
    }
}

pub fn state_at(blocks: &Blocks, pos: Pos) -> &str {
    blocks.get(&pos).map_or(AIR, String::as_str)
}

pub fn put(blocks: &mut Blocks, set: &Set) {
    if set.new == AIR {
        blocks.remove(&set.pos);
    } else {
        blocks.insert(set.pos, set.new.clone());
    }
}

fn blocks(json: &Value) -> Result<Blocks> {
    let mut found = Blocks::new();
    for (state, rows) in json.as_object().ok_or("blocks")? {
        for row in rows.as_array().ok_or("rows")? {
            let row = row.as_str().ok_or("row")?;
            let [xs, y, z] = row.split(' ').collect::<Vec<_>>()[..] else {
                return Err(format!("row {row}").into());
            };
            let (first, last) = xs.split_once("..").unwrap_or((xs, xs));
            for x in first.parse()?..=last.parse()? {
                found.insert([x, y.parse()?, z.parse()?], state.clone());
            }
        }
    }
    Ok(found)
}

fn entries(lines: &[String]) -> Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = Vec::with_capacity(lines.len());
    let mut open: Vec<usize> = Vec::new();
    let mut tick = 0;
    for line in lines {
        if let Some(next) = line.strip_prefix('@') {
            let next = next.parse()?;
            if next < tick {
                return Err(format!("tick {next} after {tick}").into());
            }
            tick = next;
            open.clear();
            continue;
        }
        let (depth, text) = line.split_once(' ').ok_or_else(|| line.clone())?;
        // A line that begins with `!` is the recorder saying that it missed something.
        let depth: usize = depth.parse().map_err(|_| line.clone())?;
        if depth > open.len() {
            return Err(format!("nothing around {line}").into());
        }
        open.truncate(depth);
        let what = what(text).map_err(|e| format!("{line}: {e}"))?;
        entries.push(Entry {
            tick,
            inside: open.last().copied(),
            what,
        });
        open.push(entries.len() - 1);
    }
    Ok(entries)
}

/// The words of a line, one after the other.
struct Words<'a>(std::str::Split<'a, char>);

impl Words<'_> {
    fn text(&mut self) -> Result<String> {
        Ok(self.0.next().ok_or("too short")?.to_owned())
    }

    fn number<T: std::str::FromStr<Err = std::num::ParseIntError>>(&mut self) -> Result<T> {
        Ok(self.0.next().ok_or("too short")?.parse()?)
    }

    fn pos(&mut self) -> Result<Pos> {
        Ok([self.number()?, self.number()?, self.number()?])
    }

    fn timer(&mut self, fluid: bool) -> Result<Timer> {
        Ok(Timer {
            fluid,
            pos: self.pos()?,
            name: self.text()?,
        })
    }

    fn event(&mut self) -> Result<BlockEvent> {
        Ok(BlockEvent {
            pos: self.pos()?,
            block: self.text()?,
            data: [self.number()?, self.number()?],
        })
    }

    /// The word a line ends with when that is the case.
    fn ends_with(&mut self, word: &str) -> Result<bool> {
        match self.0.next() {
            None => Ok(false),
            Some(found) if found == word => Ok(true),
            Some(found) => Err(format!("{found} instead of {word}").into()),
        }
    }
}

fn what(text: &str) -> Result<What> {
    let (kind, rest) = text.split_once(' ').unwrap_or((text, ""));
    if kind == "command" {
        return Ok(What::Command(rest.to_owned()));
    }
    let mut words = Words(rest.split(' '));
    if rest.is_empty() {
        words.0.next();
    }
    let what = match kind {
        "tick" => What::Tick,
        "block_entities" => What::BlockEntities,
        "entity" => What::Entity(words.text()?),
        "set" | "chunk" => What::Set(Set {
            pos: words.pos()?,
            old: words.text()?,
            new: words.text()?,
            flags: words.number()?,
            refused: words.ends_with("refused")?,
            chunk: kind == "chunk",
        }),
        "same" => What::Same {
            pos: words.pos()?,
            state: words.text()?,
            flags: words.number()?,
        },
        "ask" | "ask_fluid" => What::Ask {
            timer: words.timer(kind == "ask_fluid")?,
            delay: words.number()?,
            priority: words.text()?,
            waits: words.ends_with("waits")?,
        },
        "run" | "run_fluid" => What::Run(words.timer(kind == "run_fluid")?),
        "random" | "random_fluid" => What::Random(words.timer(kind == "random_fluid")?),
        "ask_event" => What::AskEvent(words.event()?),
        "event" => What::Event {
            event: words.event()?,
            refused: words.ends_with("refused")?,
        },
        "update" => What::Update {
            pos: words.pos()?,
            from: words.text()?,
        },
        "shape" => What::Shape {
            pos: words.pos()?,
            side: words.text()?,
            becomes: words.0.next().map(str::to_owned),
        },
        "spawn" => What::Spawn {
            pos: words.pos()?,
            entity: words.text()?,
            item: match words.0.next() {
                Some(item) => Some((item.to_owned(), words.number()?)),
                None => None,
            },
        },
        "level_event" => What::LevelEvent {
            pos: words.pos()?,
            kind: words.number()?,
            data: words.number()?,
        },
        _ => return Err("unknown kind".into()),
    };
    if let Some(more) = words.0.next() {
        return Err(format!("{more} is too much").into());
    }
    Ok(what)
}
