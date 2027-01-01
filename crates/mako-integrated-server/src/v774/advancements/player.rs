//! What one player has reached, and what the client has heard of it.

use std::sync::Arc;

use mako_protocol::v774::screens::clientbound::{
    AdvancementProgress, CriterionProgress, UpdateAdvancements,
};
use mako_protocol::v774::slot::Slot;

use super::{Advancements, Entry, SavedAdvancements};

/// The slots of the player's menu that count: armour, inventory, hotbar and off hand, but not the
/// crafting grid.
const OWN_SLOTS: std::ops::Range<usize> = 5..46;

/// An advancement that was finished just now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Earned {
    pub id: String,
    pub experience: i32,
}

/// What one player has reached.
#[derive(Debug)]
pub struct Progress {
    all: Arc<Advancements>,
    entries: Vec<State>,
    /// What the save says of advancements and criteria that no file has today, as far as there is room
    /// for it beside all others.
    unknown: SavedAdvancements,
    started: bool,
    news: bool,
}

#[derive(Debug)]
struct State {
    /// When each criterion was met.
    met: Vec<Option<i64>>,
    done: bool,
    /// The client has it.
    shown: bool,
    changed: bool,
}

impl Entry {
    fn is_done(&self, met: &[Option<i64>]) -> bool {
        let is_met = |&criterion: &usize| met.get(criterion).is_some_and(Option::is_some);
        !self.groups.is_empty() && self.groups.iter().all(|group| group.iter().any(is_met))
    }
}

impl Progress {
    pub fn new(all: Arc<Advancements>, saved: SavedAdvancements) -> Self {
        let mut unknown = saved;
        let entries = all.entries.iter().map(|entry| {
            let mut saved = unknown.remove(&entry.wire.id).unwrap_or_default();
            let met: Vec<Option<i64>> = entry
                .criteria
                .iter()
                .map(|name| saved.remove(name))
                .collect();
            if !saved.is_empty() {
                unknown.insert(entry.wire.id.clone(), saved);
            }
            State {
                done: entry.is_done(&met),
                met,
                shown: false,
                changed: false,
            }
        });
        let entries = entries.collect();
        let left_out = all.room.trim(&mut unknown);
        if left_out > 0 {
            log::warn!("{left_out} criteria of advancements have no room in the player file");
        }
        Self {
            entries,
            all,
            unknown,
            started: false,
            news: false,
        }
    }

    /// Slot `changed` of the player's own menu (46 slots) is different now.
    pub fn inventory_changed(&mut self, menu: &[Slot], changed: usize, now: i64) -> Vec<Earned> {
        let mut earned = Vec::new();
        let Some(stack) = menu.get(changed).filter(|_| OWN_SLOTS.contains(&changed)) else {
            return earned;
        };
        let takes = |items: &[i32], stack: &Slot| {
            !stack.is_empty() && items.binary_search(&stack.item_id).is_ok()
        };
        let all = self.all.clone();
        for having in &all.having_items {
            let state = &self.entries[having.entry];
            // The rest of a finished entry is neither told nor saved (run 53168052459).
            if state.done || state.met[having.criterion].is_some() {
                continue;
            }
            let counts = match having.conditions.as_slice() {
                [] => true,
                [items] => takes(items, stack),
                several => several.iter().all(|items| {
                    let mut own = menu.iter().take(OWN_SLOTS.end).skip(OWN_SLOTS.start);
                    own.any(|stack| takes(items, stack))
                }),
            };
            if counts {
                earned.extend(self.meet(having.entry, having.criterion, now));
            }
        }
        earned
    }

    /// Meets one criterion, or all of them without a name.
    pub fn grant(&mut self, id: &str, criterion: Option<&str>, now: i64) -> Option<Earned> {
        let (at, numbers) = self.find(id, criterion)?;
        let mut earned = None;
        for number in numbers {
            earned = self.meet(at, number, now).or(earned);
        }
        earned
    }

    /// Takes one criterion away, or all of them without a name.
    pub fn revoke(&mut self, id: &str, criterion: Option<&str>) {
        let Some((at, numbers)) = self.find(id, criterion) else {
            return;
        };
        let state = &mut self.entries[at];
        for number in numbers {
            if state.met[number].take().is_some() {
                state.changed = true;
                self.news = true;
            }
        }
        state.done = self.all.entries[at].is_done(&state.met);
    }

    fn find(&self, id: &str, criterion: Option<&str>) -> Option<(usize, std::ops::Range<usize>)> {
        let at = *self.all.by_name.get(id)?;
        let criteria = &self.all.entries[at].criteria;
        let numbers = match criterion {
            Some(name) => {
                let number = criteria.iter().position(|other| other == name)?;
                number..number + 1
            }
            None => 0..criteria.len(),
        };
        Some((at, numbers))
    }

    fn meet(&mut self, at: usize, criterion: usize, now: i64) -> Option<Earned> {
        let (state, entry) = (&mut self.entries[at], &self.all.entries[at]);
        if state.met[criterion].is_some() {
            return None;
        }
        state.met[criterion] = Some(now);
        state.changed = true;
        self.news = true;
        if state.done || !entry.is_done(&state.met) {
            return None;
        }
        state.done = true;
        Some(Earned {
            id: entry.wire.id.clone(),
            experience: entry.experience,
        })
    }

    /// What the client has to hear since the last call; the first one starts it anew.
    pub fn update(&mut self) -> Option<UpdateAdvancements> {
        let reset = !self.started;
        if !reset && !self.news {
            return None;
        }
        (self.started, self.news) = (true, false);
        let mut update = UpdateAdvancements {
            reset,
            added: Vec::new(),
            removed: Vec::new(),
            progress: Vec::new(),
            show: true,
        };
        let visible = self.visible();
        for &at in &self.all.order {
            let (entry, state) = (&self.all.entries[at], &mut self.entries[at]);
            let was = std::mem::replace(&mut state.shown, visible[at]);
            let changed = std::mem::take(&mut state.changed);
            if !visible[at] {
                if was {
                    update.removed.push(entry.wire.id.clone());
                }
                continue;
            }
            if !was {
                update.added.push(entry.wire.clone());
            }
            if changed || !was {
                let criteria = entry.criteria.iter().zip(&state.met);
                update.progress.push(AdvancementProgress {
                    id: entry.wire.id.clone(),
                    criteria: criteria
                        .map(|(name, &obtained)| CriterionProgress {
                            criterion: name.clone(),
                            obtained,
                        })
                        .collect(),
                });
            }
        }
        let empty = update.removed.is_empty() && update.progress.is_empty();
        (reset || !empty).then_some(update)
    }

    /// An entry is visible when it or one below it is done. Otherwise it needs a display that is not
    /// hidden, and a done entry with a display one step above it, or two steps when the one between
    /// has such a display as well. Right in all 180 recorded states.
    fn visible(&self) -> Vec<bool> {
        let entries = &self.all.entries;
        let mut visible: Vec<bool> = self.entries.iter().map(|state| state.done).collect();
        for &at in self.all.order.iter().rev() {
            if visible[at]
                && let Some(parent) = entries[at].parent
            {
                visible[parent] = true;
            }
        }
        let is_open = |at: usize| entries[at].is_drawn() && !entries[at].is_hidden();
        let leads = |at: usize| self.entries[at].done && entries[at].is_drawn();
        for (at, entry) in entries.iter().enumerate() {
            let Some(parent) = entry.parent.filter(|_| is_open(at)) else {
                continue;
            };
            let above = entries[parent].parent.filter(|_| is_open(parent));
            visible[at] |= leads(parent) || above.is_some_and(leads);
        }
        visible
    }

    pub fn saved(&self) -> SavedAdvancements {
        let mut saved = self.unknown.clone();
        for (entry, state) in self.all.entries.iter().zip(&self.entries) {
            for (name, met) in entry.criteria.iter().zip(&state.met) {
                if let Some(met) = met {
                    let criteria = saved.entry(entry.wire.id.clone()).or_default();
                    criteria.insert(name.clone(), *met);
                }
            }
        }
        saved
    }
}
