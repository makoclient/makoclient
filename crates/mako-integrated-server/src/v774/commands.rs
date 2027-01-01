//! The texts of what a player is told in an own world, as the protocol writes them.

use mako_protocol::v774::nbt::Nbt;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sky {
    #[default]
    Clear,
    Rain,
    Thunder,
}

pub fn text(value: &str) -> Nbt {
    Nbt::Compound(vec![("text".into(), Nbt::String(value.into()))])
}

pub fn string(value: &str) -> Nbt {
    Nbt::String(value.into())
}

pub fn compound(entries: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

/// What pointing at the name of an entity shows.
pub fn who_it_is(kind: &str, name: Nbt, uuid: u128) -> Nbt {
    let uuid = [96, 64, 32, 0].map(|shift| (uuid >> shift) as u32 as i32);
    compound(vec![
        ("action", string("show_entity")),
        ("id", string(kind)),
        ("name", name),
        ("uuid", Nbt::IntArray(uuid.to_vec())),
    ])
}

/// A line of the language file with its places filled. Parts of different types go into a list
/// as the protocol writes them: whatever is no compound becomes one with an empty name.
pub fn tr(key: &str, with: Vec<Nbt>) -> Nbt {
    let mut entries = vec![("translate".into(), Nbt::String(key.into()))];
    if !with.is_empty() {
        let plain = with.iter().all(|part| matches!(part, Nbt::String(_)));
        let wrap = |part: Nbt| match part {
            Nbt::Compound(_) => part,
            other if plain => other,
            other => Nbt::Compound(vec![(String::new(), other)]),
        };
        entries.push((
            "with".into(),
            Nbt::List(with.into_iter().map(wrap).collect()),
        ));
    }
    Nbt::Compound(entries)
}
