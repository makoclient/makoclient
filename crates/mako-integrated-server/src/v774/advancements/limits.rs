//! The advancements in the player file. It may have 1 MiB, or it does not open any more, and the data of
//! the items takes up to 768 KiB of that.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::SavedAdvancements;

/// All 125 advancements of the game take about 20 KiB.
const MAX_BYTES: usize = 128 * 1024;

/// What is left of the part of the file. The definitions take theirs first, as if everything in them
/// was met: whatever a player can earn is also saved and never earned twice.
#[derive(Debug, Clone, Copy)]
pub(super) struct Room(usize);

impl Default for Room {
    fn default() -> Self {
        Self(MAX_BYTES)
    }
}

impl Room {
    /// False when there is not enough for an entry with all these criteria.
    pub fn take(&mut self, id: &str, criteria: &[String]) -> bool {
        // No time is longer than the smallest number.
        let criteria = criteria
            .iter()
            .map(|name| written(name) + written(i64::MIN));
        let takes: usize = criteria.map(|takes| takes + ":,".len()).sum();
        let left = self.0.checked_sub(written(id) + ":{},".len() + takes);
        self.0 = left.unwrap_or(self.0);
        left.is_some()
    }

    /// Leaves out what has no room, and says how many criteria that were.
    pub fn trim(mut self, saved: &mut SavedAdvancements) -> usize {
        let mut left_out = 0;
        saved.retain(|id, criteria| {
            let names: Vec<String> = criteria.keys().cloned().collect();
            let fits = self.take(id, &names);
            left_out += if fits { 0 } else { names.len() };
            fits
        });
        left_out
    }
}

/// The bytes of a value in the file.
fn written(value: impl Serialize) -> usize {
    serde_json::to_vec(&value).map_or(MAX_BYTES, |bytes| bytes.len())
}

/// Reads what it can. A value of the wrong kind must not cost the player the whole file.
pub fn read_saved<'de, D: Deserializer<'de>>(
    file: D,
) -> Result<Option<SavedAdvancements>, D::Error> {
    let mut wrong = 0;
    let saved = match Value::deserialize(file)? {
        Value::Null => None,
        Value::Object(entries) => {
            let mut saved = SavedAdvancements::new();
            for (id, criteria) in entries {
                let Value::Object(criteria) = criteria else {
                    wrong += 1;
                    continue;
                };
                let count = criteria.len();
                let criteria = criteria.into_iter();
                let criteria = criteria.filter_map(|(name, met)| Some((name, met.as_i64()?)));
                let criteria: std::collections::BTreeMap<String, i64> = criteria.collect();
                wrong += count - criteria.len();
                saved.insert(id, criteria);
            }
            Some(saved)
        }
        _ => {
            wrong += 1;
            None
        }
    };
    if wrong > 0 {
        log::warn!("{wrong} values about advancements in the player file are wrong and left out");
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_world_v774::ItemRegistry;
    use serde_json::json;

    use super::super::super::save::{PlayerDataV774, read_player, write_player};
    use super::super::{Advancements, Progress};
    use super::*;

    #[test]
    fn the_room_is_counted_as_it_is_written() {
        let strange = ["\u{1}", "\"", "\u{1f600}", "plain"];
        let mut saved = SavedAdvancements::new();
        for number in 0..20_000 {
            let name = strange[number % 4].repeat(number % 9);
            let id = format!("{name}{}", number / 3);
            saved.entry(id).or_default().insert(name, i64::MIN);
        }
        assert!(Room::default().trim(&mut saved) > 0);
        let bytes = written(&saved);
        assert!(bytes <= MAX_BYTES, "{bytes}");
        // Each entry counts one comma too many, and the next one had no room with less than 200 bytes.
        assert!(bytes + saved.len() + 200 > MAX_BYTES, "{bytes}");
    }

    #[test]
    fn whatever_can_be_earned_is_saved() {
        let criterion = "c".repeat(300);
        let trigger = json!({"trigger": "minecraft:impossible"});
        let file = json!({"criteria": {criterion: trigger}}).to_string();
        let id = |number: usize| format!("a:{number}");
        let files = (0..1000).map(|number| (id(number), file.clone().into_bytes()));
        let files: Vec<(String, Vec<u8>)> = files.collect();
        let all = Advancements::read(&files, &ItemRegistry::empty(), &mut |_| None);
        assert!((300..500).contains(&all.len()), "{}", all.len());
        let all = Arc::new(all);

        let strange = (0..1000).map(|number| (format!("b:{number}"), [(id(0), 1)].into()));
        let mut progress = Progress::new(all.clone(), strange.collect());
        let earn = |progress: &mut Progress| {
            let earned = (0..1000).filter(|&at| progress.grant(&id(at), None, i64::MIN).is_some());
            earned.count()
        };
        assert_eq!(earn(&mut progress), all.len());
        let saved = progress.saved();
        assert!(written(&saved) <= MAX_BYTES);
        assert_eq!(earn(&mut Progress::new(all, saved)), 0, "nothing twice");
    }

    #[test]
    fn a_wrong_value_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let mut data = PlayerDataV774::new();
        data.experience = 5;
        write_player(dir.path(), 1, &data).unwrap();
        let file = std::fs::read_dir(dir.path().join("players")).unwrap();
        let file = file.map(|file| file.unwrap().path()).next().unwrap();
        let whole = std::fs::read_to_string(&file).unwrap();
        let read = |field: Value| {
            let mut json: Value = serde_json::from_str(&whole).unwrap();
            json["advancements"] = field;
            std::fs::write(&file, json.to_string()).unwrap();
            let data = read_player(dir.path(), 1).unwrap().unwrap();
            assert_eq!(data.experience, 5);
            data.advancements
        };
        for wrong in [json!(null), json!([1]), json!(7), json!("a")] {
            assert_eq!(read(wrong.clone()), None, "{wrong}");
            let saved = read(json!({"a:b": wrong, "a:c": {"c": 1}})).unwrap();
            assert_eq!(
                saved,
                [("a:c".to_owned(), [("c".to_owned(), 1)].into())].into()
            );
        }
        let saved = read(json!({"a:b": {"c": 1.5, "d": 2, "e": null}})).unwrap();
        assert_eq!(saved["a:b"], [("d".to_owned(), 2)].into());
    }

    /// What an older Mako does with our field, and we with one of a newer Mako.
    #[test]
    fn a_player_file_with_an_unknown_field_or_without_ours_opens() {
        let dir = tempfile::tempdir().unwrap();
        let mut data = PlayerDataV774::new();
        data.experience = 5;
        write_player(dir.path(), 1, &data).unwrap();
        let file = std::fs::read_dir(dir.path().join("players")).unwrap();
        let file = file.map(|file| file.unwrap().path()).next().unwrap();
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let fields = json.as_object_mut().unwrap();
        assert!(fields.remove("advancements").is_some());
        fields.insert(
            "of_tomorrow".into(),
            serde_json::json!({"a": [1, {"b": 2}]}),
        );
        std::fs::write(&file, json.to_string()).unwrap();
        assert_eq!(read_player(dir.path(), 1).unwrap(), Some(data));
    }
}
