//! An item as a command names it, and as its answer shows it.

use mako_protocol::v774::nbt::Nbt;
use mako_world_v774::ItemEntry;

use super::super::State;
use super::words::{Parsed, Words, full, wrong};
use crate::v774::commands::{string, tr};

pub(super) fn item(words: &mut Words<'_>, state: &State) -> Parsed<String> {
    let (at, word) = words.need()?;
    let name = full(word);
    if state.config.items.index(&name).is_some() {
        Ok(name)
    } else {
        let with = vec![Nbt::String(name)];
        Err(wrong("argument.item.id.invalid", with, at))
    }
}

fn item_name(item: &ItemEntry) -> Nbt {
    let key = item
        .components
        .get("minecraft:item_name")
        .and_then(|name| name.get("translate"))
        .and_then(|key| key.as_str());
    tr(key.unwrap_or(&item.name), Vec::new())
}

/// The name of a stack in brackets, which shows the item when it is pointed at.
pub(super) fn in_brackets(name: &str, entry: &ItemEntry) -> Nbt {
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
    shown
}
