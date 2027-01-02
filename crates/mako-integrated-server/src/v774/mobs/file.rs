//! The text of `mobs.json`.

use std::sync::Arc;

use serde::Serialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::Deserializer;

use super::MobKind;
use crate::v774::save::{
    MAX_SAVED_MOBS, MAX_SAVED_ORBS, SavedMobV774, SavedMobsV774, SavedOrbV774,
};

/// Entries of the list of mobs that this version cannot read, as they stand in the file and with a
/// comma between them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OtherMobs(Arc<str>);

impl OtherMobs {
    pub(in crate::v774) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[cfg(test)]
    pub(in crate::v774) fn count(&self) -> usize {
        entries(&format!("[{}]", self.0)).unwrap().count()
    }

    /// These and `more`, which is left out if it cannot be written.
    pub(super) fn with(&self, more: &[SavedMobV774]) -> Self {
        let more = more
            .iter()
            .filter_map(|mob| serde_json::to_string(mob).ok());
        let mut text = self.0.to_string();
        more.for_each(|mob| add(&mut text, &mob));
        Self(text.into())
    }
}

/// Puts an entry into a list without its brackets.
fn add(list: &mut String, entry: &str) {
    if !list.is_empty() && !entry.is_empty() {
        list.push(',');
    }
    list.push_str(entry);
}

/// The text of the value that `rest` begins with. What follows stays in `rest`.
fn value<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let text: &'a str = rest;
    let mut values = Deserializer::from_str(text).into_iter::<IgnoredAny>();
    values.next()?.ok()?;
    let (value, after) = text.split_at_checked(values.byte_offset())?;
    *rest = after;
    Some(value.trim_ascii())
}

fn sign(rest: &mut &str, sign: char) -> bool {
    let after = rest.trim_ascii_start().strip_prefix(sign);
    *rest = after.unwrap_or(rest);
    after.is_some()
}

/// The fields of an object.
fn fields(mut rest: &str) -> Option<Vec<(String, &str)>> {
    let mut fields = Vec::new();
    if !sign(&mut rest, '{') {
        return None;
    }
    while !sign(&mut rest, '}') {
        if !fields.is_empty() && !sign(&mut rest, ',') {
            return None;
        }
        let name = serde_json::from_str(value(&mut rest)?).ok()?;
        if !sign(&mut rest, ':') {
            return None;
        }
        fields.push((name, value(&mut rest)?));
    }
    Some(fields)
}

/// The entries of a list that was read before, so only its end ends it.
fn entries(list: &str) -> Option<impl Iterator<Item = &str>> {
    let mut rest = list.trim_ascii().strip_prefix('[')?.strip_suffix(']')?;
    Some(std::iter::from_fn(move || {
        sign(&mut rest, ',');
        value(&mut rest)
    }))
}

/// The entries of a list that can be read, at most `most`. The others are left out.
fn readable<T: DeserializeOwned>(
    list: Option<&str>,
    most: usize,
    fine: impl Fn(&T) -> bool,
    what: &str,
) -> Option<Vec<T>> {
    let Some(list) = list else {
        return Some(Vec::new());
    };
    let (mut read, mut left_out) = (Vec::new(), 0);
    for entry in entries(list)? {
        match serde_json::from_str(entry) {
            Ok(entry) if read.len() < most && fine(&entry) => read.push(entry),
            _ => left_out += 1,
        }
    }
    if left_out > 0 {
        log::warn!("{left_out} {what} of the world are broken or too many");
    }
    Some(read)
}

/// `None` for a file that is no list of mobs at all.
pub(in crate::v774) fn parse(bytes: &[u8]) -> Option<SavedMobsV774> {
    let fields = fields(std::str::from_utf8(bytes).ok()?)?;
    let field = |name: &str| {
        let found = fields.iter().find(|(field, _)| field == name);
        found.map(|(_, value)| *value)
    };
    let (mut mobs, mut others, mut count) = (Vec::new(), String::new(), 0);
    for entry in entries(field("mobs")?)? {
        match serde_json::from_str::<SavedMobV774>(entry) {
            Ok(mob)
                if MobKind::from_name(&mob.kind).is_some()
                    && mob.is_valid()
                    && mobs.len() < MAX_SAVED_MOBS =>
            {
                mobs.push(mob);
            }
            _ => {
                count += 1;
                add(&mut others, entry);
            }
        }
    }
    if count > 0 {
        log::warn!("{count} mobs of the world stay in its file: this version cannot show them");
    }
    Some(SavedMobsV774 {
        mobs,
        others: OtherMobs(others.into()),
        orbs: readable(
            field("orbs"),
            MAX_SAVED_ORBS,
            SavedOrbV774::is_valid,
            "experience orbs",
        )?,
        populated: serde_json::from_str(field("populated")?).ok()?,
        populated_far: readable(
            field("populated_far"),
            usize::MAX,
            |_| true,
            "squares of visited chunks",
        )?,
    })
}

pub(in crate::v774) fn text(format: u32, saved: &SavedMobsV774) -> serde_json::Result<String> {
    let mut mobs = String::new();
    for mob in &saved.mobs {
        add(&mut mobs, &serde_json::to_string(mob)?);
    }
    add(&mut mobs, &saved.others.0);
    let mut text = format!(r#"{{"format":{format},"mobs":[{mobs}]"#);
    drop(mobs);
    if !saved.orbs.is_empty() {
        add_field(&mut text, "orbs", &saved.orbs)?;
    }
    add_field(&mut text, "populated", &saved.populated)?;
    if !saved.populated_far.is_empty() {
        add_field(&mut text, "populated_far", &saved.populated_far)?;
    }
    text.push('}');
    Ok(text)
}

fn add_field(text: &mut String, name: &str, value: &impl Serialize) -> serde_json::Result<()> {
    text.push_str(&format!(r#","{name}":{}"#, serde_json::to_string(value)?));
    Ok(())
}
