//! What a player of an own world reaches, and who hears of it.

use mako_protocol::v774::play::clientbound::SystemChat;
use mako_protocol::v774::screens::clientbound::SelectAdvancementsTab;
use mako_protocol::v774::screens::serverbound::AdvancementTab;
use mako_protocol::v774::slot::Slot;

use super::super::advancements::{Progress, SavedAdvancements};
use super::{Output, Session, SessionError};
use crate::save::now_ms;

#[derive(Debug, Default)]
pub(super) struct Reached {
    progress: Option<Progress>,
    /// The player's menu as it was counted last. It starts empty, so that whatever a player brings
    /// along counts.
    counted: Vec<Option<Stack>>,
    tab: Option<String>,
}

/// What a change of a slot is told by. Not by the other data of the item, which can be large: no
/// condition we read asks for it. One that does would need more here, and so would `revoke`, after which
/// what lies there has to count again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stack {
    item: i32,
    count: i32,
    wear: Option<i32>,
}

impl Stack {
    fn of(slot: &Slot) -> Option<Self> {
        (!slot.is_empty()).then(|| Self {
            item: slot.item_id,
            count: slot.count,
            wear: slot.damage(),
        })
    }
}

impl Session {
    pub(super) fn restore_advancements(&mut self, saved: Option<SavedAdvancements>) {
        let all = self.config.advancements.clone();
        self.reached.progress = Some(Progress::new(all, saved.unwrap_or_default()));
    }

    pub fn saved_advancements(&self) -> Option<SavedAdvancements> {
        self.reached.progress.as_ref().map(Progress::saved)
    }

    /// Counts the slots that changed since the last tick and tells the client what is new.
    pub(super) fn tick_advancements(&mut self, out: &mut Output) -> Result<(), SessionError> {
        if self.config.advancements.is_empty() {
            return Ok(());
        }
        let all = self.config.advancements.clone();
        let Reached {
            progress, counted, ..
        } = &mut self.reached;
        let progress =
            progress.get_or_insert_with(|| Progress::new(all.clone(), Default::default()));
        let menu = &self.inventory.player_slots;
        counted.resize(menu.len(), None);
        let mut earned = Vec::new();
        for (at, (slot, counted)) in menu.iter().zip(counted).enumerate() {
            let stack = Stack::of(slot);
            if stack == *counted {
                continue;
            }
            *counted = stack;
            earned.extend(progress.inventory_changed(menu, at, now_ms()));
        }
        let mut points = 0i32;
        for reached in earned {
            if let Some(content) = all.announcement(&reached.id, self.chat_name()) {
                let line = SystemChat {
                    content,
                    action_bar: false,
                };
                // Not `send_all`, which comes after the player's own packets: the line goes first.
                out.send(&line)?;
                out.send_others(&line)?;
            }
            points = points.saturating_add(reached.experience.max(0));
        }
        // The real server tells the score, then the update, then the experience bar (run 53168052459).
        let mut gained = Output::default();
        if points > 0 {
            self.add_experience(points, &mut gained)?;
        }
        out.own.extend(gained.broadcast.iter().cloned());
        out.others.extend(gained.broadcast);
        if let Some(update) = self.reached.progress.as_mut().and_then(Progress::update) {
            out.send(&update)?;
        }
        out.own.extend(gained.own);
        Ok(())
    }

    /// The player looks at a tab. The server answers when another one is chosen by that.
    pub(super) fn open_tab(
        &mut self,
        seen: AdvancementTab,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let AdvancementTab::Open(id) = seen else {
            return Ok(());
        };
        let all = &self.config.advancements;
        if !all.contains(&id) {
            return Ok(());
        }
        let tab = all.is_tab(&id).then_some(id);
        if tab == self.reached.tab {
            return Ok(());
        }
        self.reached.tab.clone_from(&tab);
        out.send(&SelectAdvancementsTab { id: tab })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use mako_protocol::v774::nbt::Nbt;
    use mako_protocol::v774::slot::DataComponent;
    use serde_json::json;

    use super::super::ServerConfig;
    use super::*;
    use crate::v774::advancements::Advancements;

    fn any_change_counts() -> Session {
        let trigger = json!({"trigger": "minecraft:inventory_changed"});
        let file = json!({"criteria": {"c": trigger}}).to_string().into_bytes();
        let config = ServerConfig::default();
        let all = Advancements::read(&[("a:b".into(), file)], &config.items, &mut |_| None);
        Session::new(ServerConfig {
            advancements: Arc::new(all),
            ..config
        })
    }

    fn worn(damage: i32) -> Slot {
        Slot {
            count: 1,
            item_id: 3,
            added: vec![DataComponent::Damage(damage)],
            removed: Vec::new(),
        }
    }

    #[test]
    fn a_change_of_item_count_or_wear_counts() {
        let more = Slot {
            count: 2,
            ..worn(1)
        };
        let other = Slot {
            item_id: 4,
            ..worn(1)
        };
        let changes = [worn(1), worn(2), more, other, Slot::empty()];
        for (number, change) in changes.into_iter().enumerate() {
            let mut session = any_change_counts();
            session.inventory.player_slots = vec![worn(1); 46];
            let mut out = Output::default();
            session.tick_advancements(&mut out).unwrap();
            session.restore_advancements(None);
            session.inventory.player_slots[40] = change;
            session.tick_advancements(&mut out).unwrap();
            let counted = session.saved_advancements().unwrap().len();
            assert_eq!(counted, usize::from(number > 0), "{number}");
        }
    }

    #[test]
    fn a_tick_does_not_look_at_the_data_of_the_items() {
        let mut session = any_change_counts();
        let data = Nbt::Compound(vec![("a".into(), Nbt::List(vec![Nbt::Byte(1); 50 * 1024]))]);
        let heavy = Slot {
            added: vec![DataComponent::CustomData(data)],
            ..worn(1)
        };
        session.inventory.player_slots = vec![heavy; 46];
        let start = Instant::now();
        for _ in 0..10_000 {
            let mut out = Output::default();
            session.tick_advancements(&mut out).unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
