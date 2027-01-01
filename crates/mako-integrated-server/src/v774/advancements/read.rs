//! Reads the files of the advancements.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use mako_protocol::packet::Packet;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::screens::clientbound::{
    Advancement, AdvancementDisplay, AdvancementProgress, CriterionProgress, FLAG_BACKGROUND,
    FLAG_HIDDEN, FLAG_TOAST, FRAME_CHALLENGE, FRAME_GOAL, FRAME_TASK, UpdateAdvancements,
};
use mako_protocol::v774::slot::Slot;
use mako_world_v774::ItemRegistry;
use serde::Deserialize;
use serde_json::Value;

use super::limits::Room;
use super::place::places;
use super::{Advancements, Entry, HavingItems};

const IMPOSSIBLE: &str = "minecraft:impossible";
const INVENTORY_CHANGED: &str = "minecraft:inventory_changed";

#[derive(Deserialize)]
struct RawAdvancement {
    parent: Option<String>,
    display: Option<RawDisplay>,
    criteria: BTreeMap<String, RawCriterion>,
    requirements: Option<Vec<Vec<String>>>,
    #[serde(default)]
    rewards: RawRewards,
    #[serde(default)]
    sends_telemetry_event: bool,
}

#[derive(Default, Deserialize)]
struct RawRewards {
    #[serde(default)]
    experience: i32,
}

#[derive(Deserialize)]
struct RawCriterion {
    trigger: String,
    conditions: Option<Value>,
}

#[derive(Deserialize)]
struct RawDisplay {
    title: Value,
    description: Value,
    icon: RawIcon,
    #[serde(default)]
    frame: RawFrame,
    background: Option<String>,
    #[serde(default)]
    hidden: bool,
    #[serde(default = "yes")]
    show_toast: bool,
    #[serde(default = "yes")]
    announce_to_chat: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct RawIcon {
    id: String,
    #[serde(default = "one")]
    count: i32,
}

fn one() -> i32 {
    1
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum RawFrame {
    #[default]
    Task,
    Challenge,
    Goal,
}

/// Only what is known here: with any other field the criterion must not be met.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInventory {
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItem {
    items: String,
}

impl Advancements {
    /// Reads `(name, file)` pairs, such as `minecraft:story/root`. The client sees children of the
    /// same parent from top to bottom in the order of `files`.
    pub fn read(
        files: &[(String, Vec<u8>)],
        items: &ItemRegistry,
        read_tag: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Self {
        let mut read: Vec<Read> = Vec::new();
        let mut room = Room::default();
        for (id, file) in files {
            match read_file(id, file, items) {
                Ok(found) if room.take(id, &found.0.criteria) => read.push(found),
                Ok(_) => log::warn!("the advancement {id} is left out: no player file has room"),
                Err(error) => log::warn!("the advancement {id} is left out: {error}"),
            }
        }
        let (mut parents, mut order) = link(&read);
        if order.len() < read.len() {
            let mut kept = vec![false; read.len()];
            order.iter().for_each(|&at| kept[at] = true);
            let lost = read.iter().zip(&kept).filter(|(_, kept)| !**kept);
            let lost: Vec<&str> = lost.map(|((entry, _), _)| entry.wire.id.as_str()).collect();
            log::warn!("left out, as no root leads to them: {}", lost.join(", "));
            let mut kept = kept.into_iter();
            read.retain(|_| kept.next().unwrap_or(false));
            (parents, order) = link(&read);
        }

        let mut tags = Tags {
            items,
            read_tag,
            known: HashMap::new(),
        };
        let mut all = Self {
            order,
            room,
            ..Self::default()
        };
        let mut unknown = Vec::new();
        for (at, ((mut entry, triggers), parent)) in read.into_iter().zip(parents).enumerate() {
            entry.parent = parent;
            let mut complete = true;
            for (criterion, raw) in triggers.iter().enumerate() {
                if raw.trigger == IMPOSSIBLE {
                    continue;
                }
                match tags.having_items(raw) {
                    Some(conditions) => all.having_items.push(HavingItems {
                        entry: at,
                        criterion,
                        conditions,
                    }),
                    None => complete = false,
                }
            }
            if !complete {
                unknown.push(entry.wire.id.clone());
            }
            all.by_name.insert(entry.wire.id.clone(), at);
            all.entries.push(entry);
        }
        if !unknown.is_empty() {
            log::info!(
                "{} advancements have criteria that nothing meets yet: {}",
                unknown.len(),
                unknown.join(", ")
            );
        }
        let parents: Vec<Option<usize>> = all.entries.iter().map(|entry| entry.parent).collect();
        let drawn: Vec<bool> = all.entries.iter().map(Entry::is_drawn).collect();
        let places = places(&parents, &all.order, &drawn);
        for (entry, place) in all.entries.iter_mut().zip(places) {
            if let (Some(display), Some([x, y])) = (&mut entry.wire.display, place) {
                (display.x, display.y) = (x, y);
            }
        }
        all
    }
}

type Read = (Entry, Vec<RawCriterion>);

/// The parent of each, and the numbers of those a root leads to, parents first.
fn link(read: &[Read]) -> (Vec<Option<usize>>, Vec<usize>) {
    let names = read.iter().enumerate();
    let names: HashMap<&str, usize> = names
        .map(|(at, (entry, _))| (entry.wire.id.as_str(), at))
        .collect();
    let mut parents = Vec::with_capacity(read.len());
    let mut children = vec![Vec::new(); read.len()];
    let mut open = Vec::new();
    for (at, (entry, _)) in read.iter().enumerate() {
        let name = entry.wire.parent.as_deref();
        let parent = name.and_then(|name| names.get(name).copied());
        match (name, parent) {
            (None, _) => open.push(at),
            (_, Some(parent)) => children[parent].push(at),
            (Some(_), None) => {}
        }
        parents.push(parent);
    }
    let mut order = Vec::with_capacity(read.len());
    open.reverse();
    while let Some(at) = open.pop() {
        order.push(at);
        open.extend(children[at].iter().rev());
    }
    (parents, order)
}

fn read_file(id: &str, file: &[u8], items: &ItemRegistry) -> Result<Read, String> {
    let raw: RawAdvancement = serde_json::from_slice(file).map_err(|error| error.to_string())?;
    let announced = raw
        .display
        .as_ref()
        .is_some_and(|display| display.announce_to_chat);
    let display = raw.display.map(|raw| display(raw, items)).transpose()?;
    let (criteria, triggers): (Vec<String>, Vec<RawCriterion>) = raw.criteria.into_iter().unzip();
    let requirements = match raw.requirements {
        Some(groups) if !groups.is_empty() => groups,
        _ => criteria.iter().map(|name| vec![name.clone()]).collect(),
    };
    let number = |name: &String| criteria.binary_search(name).ok();
    let groups = requirements
        .iter()
        .map(|group| group.iter().filter_map(number).collect())
        .collect();
    let entry = Entry {
        wire: Advancement {
            id: id.to_owned(),
            parent: raw.parent,
            display,
            requirements,
            sends_telemetry: raw.sends_telemetry_event,
        },
        parent: None,
        criteria,
        groups,
        experience: raw.rewards.experience,
        announced,
    };
    if !arrives(&entry) {
        return Err("no client could read it".into());
    }
    Ok((entry, triggers))
}

/// Whether a client reads what we send of it.
fn arrives(entry: &Entry) -> bool {
    let criteria = entry.criteria.iter().map(|name| CriterionProgress {
        criterion: name.clone(),
        obtained: None,
    });
    let update = UpdateAdvancements {
        reset: false,
        added: vec![entry.wire.clone()],
        removed: Vec::new(),
        progress: vec![AdvancementProgress {
            id: entry.wire.id.clone(),
            criteria: criteria.collect(),
        }],
        show: true,
    };
    let sent = update.encode();
    sent.is_ok_and(|sent| UpdateAdvancements::decode(&sent).is_ok_and(|read| read == update))
}

fn display(raw: RawDisplay, items: &ItemRegistry) -> Result<AdvancementDisplay, String> {
    let item = items.index(&raw.icon.id);
    let item = item.ok_or_else(|| format!("there is no item {}", raw.icon.id))?;
    if raw.icon.count < 1 {
        return Err("its icon is empty".into());
    }
    let flags = [
        (raw.background.is_some(), FLAG_BACKGROUND),
        (raw.show_toast, FLAG_TOAST),
        (raw.hidden, FLAG_HIDDEN),
    ];
    Ok(AdvancementDisplay {
        title: text(&raw.title)?,
        description: text(&raw.description)?,
        icon: Slot {
            count: raw.icon.count,
            item_id: i32::from(item),
            ..Slot::empty()
        },
        frame: match raw.frame {
            RawFrame::Task => FRAME_TASK,
            RawFrame::Challenge => FRAME_CHALLENGE,
            RawFrame::Goal => FRAME_GOAL,
        },
        flags: flags
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, flag)| flag)
            .sum(),
        background: raw.background,
        x: 0.0,
        y: 0.0,
    })
}

fn text(value: &Value) -> Result<Nbt, String> {
    match value {
        Value::String(_) | Value::Object(_) => Nbt::from_json(value),
        _ => None,
    }
    .ok_or_else(|| "its title or description is no text".into())
}

struct Tags<'a> {
    items: &'a ItemRegistry,
    read_tag: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
    known: HashMap<String, Arc<[i32]>>,
}

impl Tags<'_> {
    /// `None` when the criterion asks for something that is not known here.
    fn having_items(&mut self, raw: &RawCriterion) -> Option<Vec<Arc<[i32]>>> {
        if raw.trigger != INVENTORY_CHANGED {
            return None;
        }
        let conditions = match &raw.conditions {
            Some(conditions) => RawInventory::deserialize(conditions).ok()?,
            None => RawInventory::default(),
        };
        let items = conditions.items.iter().map(|item| self.items(&item.items));
        items.collect()
    }

    /// The items of a name or a `#tag`; `None` when there are none.
    fn items(&mut self, name: &str) -> Option<Arc<[i32]>> {
        if let Some(known) = self.known.get(name) {
            return Some(known.clone());
        }
        let mut found = Vec::new();
        let mut seen = HashSet::from([name.to_owned()]);
        let mut open = vec![name.to_owned()];
        while let Some(name) = open.pop() {
            let Some(tag) = name.strip_prefix('#') else {
                found.extend(self.items.index(&name).map(i32::from));
                continue;
            };
            let file = (self.read_tag)(tag)?;
            let file: Value = serde_json::from_slice(&file).ok()?;
            for value in file["values"].as_array()? {
                let name = value.as_str().or_else(|| value["id"].as_str())?;
                if seen.insert(name.to_owned()) {
                    open.push(name.to_owned());
                }
            }
        }
        if found.is_empty() {
            return None;
        }
        found.sort_unstable();
        found.dedup();
        let found: Arc<[i32]> = found.into();
        self.known.insert(name.to_owned(), found.clone());
        Some(found)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const FROM: &str = "minecraft:having";

    fn file(parent: Option<&str>, trigger: &str, conditions: Value) -> Vec<u8> {
        let mut file = json!({
            "criteria": {"c": {"trigger": trigger, "conditions": conditions}},
            "display": {"icon": {"id": "minecraft:stone"}, "title": "t", "description": "d"}
        });
        if let Some(parent) = parent {
            file["parent"] = parent.into();
        }
        file.to_string().into_bytes()
    }

    fn read(files: Vec<(&str, Vec<u8>)>, tag: Option<&str>) -> Advancements {
        let items = ItemRegistry::from_items_report(br#"{"minecraft:stone": {}}"#).unwrap();
        let files = files.into_iter().map(|(id, file)| (id.to_owned(), file));
        Advancements::read(&files.collect::<Vec<_>>(), &items, &mut |_| {
            tag.map(|tag| tag.as_bytes().to_vec())
        })
    }

    fn having(conditions: Value, tag: Option<&str>) -> usize {
        let file = file(None, INVENTORY_CHANGED, conditions);
        read(vec![(FROM, file)], tag).having_items.len()
    }

    #[test]
    fn what_cannot_be_read_is_left_out() {
        let good = |parent| file(parent, IMPOSSIBLE, Value::Null);
        let stone = |from: &str, to: &str| {
            let text = String::from_utf8(good(None)).unwrap();
            assert!(text.contains(from), "{from}");
            text.replace(from, to).into_bytes()
        };
        let all = read(
            vec![
                ("a:child", good(Some("a:root"))),
                ("a:one", good(Some("a:two"))),
                ("a:two", good(Some("a:one"))),
                ("a:itself", good(Some("a:itself"))),
                ("a:orphan", good(Some("a:nowhere"))),
                ("a:orphans_child", good(Some("a:orphan"))),
                ("a:root", good(None)),
                ("a:broken", b"{".to_vec()),
                ("a:no_item", stone("minecraft:stone", "minecraft:nothing")),
                ("a:no_count", stone(r#""id""#, r#""count":0,"id""#)),
                ("a:no_text", stone(r#""t""#, "[1]")),
                (
                    "a:long",
                    stone(r#""c":"#, &format!(r#""{}":"#, "c".repeat(600))),
                ),
            ],
            None,
        );
        let ids: Vec<&str> = all.entries.iter().map(|e| e.wire.id.as_str()).collect();
        assert_eq!(ids, ["a:child", "a:root"]);
        assert_eq!(all.place("a:child"), Some([1.0, 0.0]));
        assert_eq!(all.entries[0].groups, [[0]], "each criterion is a group");
    }

    #[test]
    fn a_long_line_of_entries_is_no_problem() {
        let names: Vec<String> = (0..2_000).map(|number| format!("a:{number}")).collect();
        let parents = std::iter::once(None).chain(names.iter().map(|name| Some(name.as_str())));
        let files = names.iter().zip(parents);
        let files = files.map(|(id, parent)| (id.as_str(), file(parent, IMPOSSIBLE, Value::Null)));
        let all = read(files.collect(), None);
        assert_eq!(all.place("a:1999"), Some([1_999.0, 0.0]));
    }

    #[test]
    fn a_condition_nobody_knows_is_never_met() {
        let stone = json!({"items": "minecraft:stone"});
        assert_eq!(having(Value::Null, None), 1);
        assert_eq!(having(json!({"items": [stone]}), None), 1);
        for unknown in [
            json!({"items": [stone], "slots": {"occupied": {"min": 2}}}),
            json!({"items": [{"items": "minecraft:stone", "count": 5}]}),
            json!({"items": [{"items": "minecraft:nothing"}]}),
            json!({"items": [{"items": "#a:tag"}]}),
            json!({"items": [{"items": ["minecraft:stone"]}]}),
            json!([1]),
        ] {
            assert_eq!(having(unknown.clone(), None), 0, "{unknown}");
        }
        let trigger = file(None, "minecraft:tick", Value::Null);
        assert!(read(vec![(FROM, trigger)], None).having_items.is_empty());
    }

    #[test]
    fn a_tag_that_names_itself_ends() {
        let conditions = json!({"items": [{"items": "#a:tag"}]});
        let tag = r##"{"values": ["#a:tag", {"id": "minecraft:stone", "required": false}]}"##;
        assert_eq!(having(conditions.clone(), Some(tag)), 1);
        assert_eq!(having(conditions, Some(r##"{"values": ["#a:tag"]}"##)), 0);
    }
}
