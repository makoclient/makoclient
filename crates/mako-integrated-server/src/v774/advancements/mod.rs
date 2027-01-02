//! Advancements of an own world: the definitions of the player's own jar
//! (`data/minecraft/advancement`), what a player has reached, and what the client is told of it.
//! Recipe unlocks are in `recipes.rs`. The rules were measured on the real 1.21.11 server with
//! `tools/server-probe/advance.py`, runs 53168052459 and 53169524065.

mod chat;
mod limits;
mod place;
mod player;
mod read;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use mako_protocol::v774::screens::clientbound::{Advancement, FLAG_HIDDEN};

pub(super) use limits::read_saved;
pub use player::{Earned, Progress};

/// When each criterion was met, in milliseconds since 1970, by advancement and criterion. Only what
/// was met is in here.
pub type SavedAdvancements = BTreeMap<String, BTreeMap<String, i64>>;

/// All advancements of a world.
#[derive(Debug, Default)]
pub struct Advancements {
    entries: Vec<Entry>,
    by_name: HashMap<String, usize>,
    /// Every entry after its parent, brothers in the order of the files.
    order: Vec<usize>,
    having_items: Vec<HavingItems>,
    /// What the player file has left for entries that are not in here.
    room: limits::Room,
}

#[derive(Debug)]
struct Entry {
    /// As the client gets it.
    wire: Advancement,
    parent: Option<usize>,
    criteria: Vec<String>,
    /// The requirements with the numbers of the criteria.
    groups: Vec<Vec<usize>>,
    experience: i32,
    announced: bool,
}

/// A criterion for having items. With one condition the changed stack has to meet it, with several
/// each has to be met by some stack, and without any every change counts.
#[derive(Debug)]
struct HavingItems {
    entry: usize,
    criterion: usize,
    /// The items each condition takes, sorted.
    conditions: Vec<Arc<[i32]>>,
}

impl Entry {
    fn is_drawn(&self) -> bool {
        self.wire.display.is_some()
    }

    fn is_hidden(&self) -> bool {
        let display = self.wire.display.as_ref();
        display.is_some_and(|display| display.flags & FLAG_HIDDEN != 0)
    }
}

impl Advancements {
    fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.get(*self.by_name.get(id)?)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.by_name.contains_key(id)
    }

    /// Whether the screen has a tab for it: a root with a display.
    pub(super) fn is_tab(&self, id: &str) -> bool {
        self.entry(id)
            .is_some_and(|entry| entry.parent.is_none() && entry.is_drawn())
    }

    /// Where the client draws an advancement; `None` without a display.
    pub fn place(&self, id: &str) -> Option<[f32; 2]> {
        let display = self.entry(id)?.wire.display.as_ref()?;
        Some([display.x, display.y])
    }
}
