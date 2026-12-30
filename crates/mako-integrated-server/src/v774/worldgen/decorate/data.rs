use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use serde_json::Value;

use super::super::data::full_id;

#[derive(Debug, Default, Clone)]
pub struct FeatureData {
    pub placed: HashMap<String, Value>,
    pub configured: HashMap<String, Value>,
    pub biomes: HashMap<String, Vec<Vec<String>>>,
    pub block_tags: HashMap<String, Vec<String>>,
}

impl FeatureData {
    pub fn from_jar(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_zip(file)
    }

    fn from_zip<R: Read + Seek>(reader: R) -> Result<Self, String> {
        let mut zip = zip::ZipArchive::new(reader).map_err(|e| e.to_string())?;
        let mut data = Self::default();
        let mut nested = None;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = entry.name().map_err(|e| e.to_string())?.into_owned();
            if name.starts_with("META-INF/versions/") && name.ends_with(".jar") {
                nested = Some(name);
                continue;
            }
            if !wanted(&name) {
                continue;
            }
            let mut text = String::new();
            entry
                .read_to_string(&mut text)
                .map_err(|e| format!("{name}: {e}"))?;
            data.insert(&name, &text)?;
        }
        if !data.placed.is_empty() {
            return Ok(data);
        }
        let inner = nested.ok_or("no placed features in the jar")?;
        let mut bytes = Vec::new();
        zip.by_name(&inner)
            .map_err(|e| e.to_string())?
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        Self::from_zip(Cursor::new(bytes))
    }

    pub fn overlay_dir(&mut self, root: &Path) -> Result<(), String> {
        let mut stack = vec![root.join("data")];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let Ok(relative) = path.strip_prefix(root) else {
                    continue;
                };
                let relative = relative.to_string_lossy().replace('\\', "/");
                if wanted(&relative) {
                    let text = std::fs::read_to_string(&path)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    self.insert(&relative, &text)?;
                }
            }
        }
        Ok(())
    }

    fn insert(&mut self, name: &str, text: &str) -> Result<(), String> {
        let Some((namespace, kind, file)) = split(name) else {
            return Ok(());
        };
        let id = format!("{namespace}:{file}");
        let value: Value = serde_json::from_str(text).map_err(|e| format!("{name}: {e}"))?;
        match kind {
            Kind::Placed => {
                self.placed.insert(id, value);
            }
            Kind::Configured => {
                self.configured.insert(id, value);
            }
            Kind::Biome => {
                let steps = value
                    .get("features")
                    .and_then(Value::as_array)
                    .map(|steps| steps.iter().map(id_list).collect())
                    .unwrap_or_default();
                self.biomes.insert(id, steps);
            }
            Kind::BlockTag => {
                let list = value.get("values").map(id_list).unwrap_or_default();
                self.block_tags.insert(id, list);
            }
        }
        Ok(())
    }
}

enum Kind {
    Placed,
    Configured,
    Biome,
    BlockTag,
}

fn split(name: &str) -> Option<(&str, Kind, &str)> {
    let (namespace, rest) = name.strip_prefix("data/")?.split_once('/')?;
    let rest = rest.strip_suffix(".json")?;
    let kinds = [
        ("worldgen/placed_feature/", Kind::Placed),
        ("worldgen/configured_feature/", Kind::Configured),
        ("worldgen/biome/", Kind::Biome),
        ("tags/block/", Kind::BlockTag),
    ];
    kinds
        .into_iter()
        .find_map(|(prefix, kind)| Some((namespace, kind, rest.strip_prefix(prefix)?)))
}

fn wanted(name: &str) -> bool {
    split(name).is_some()
}

fn id_list(value: &Value) -> Vec<String> {
    let entry = |v: &Value| {
        let text = v.as_str().or_else(|| v.get("id")?.as_str())?;
        Some(match text.strip_prefix('#') {
            Some(tag) => format!("#{}", full_id(tag)),
            None => full_id(text),
        })
    };
    match value {
        Value::Array(list) => list.iter().filter_map(entry).collect(),
        other => entry(other).into_iter().collect(),
    }
}

pub fn biome_order(report: &str) -> Result<Vec<String>, String> {
    let json: Value = serde_json::from_str(report).map_err(|e| e.to_string())?;
    let entries = json
        .get("biomes")
        .and_then(Value::as_array)
        .ok_or("report without biomes")?;
    let mut order: Vec<String> = Vec::new();
    for entry in entries {
        let name = entry
            .get("biome")
            .and_then(Value::as_str)
            .map(full_id)
            .ok_or("entry without biome")?;
        if !order.contains(&name) {
            order.push(name);
        }
    }
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_sorted_by_folder() {
        let mut data = FeatureData::default();
        data.insert(
            "data/test/worldgen/biome/a.json",
            r#"{"features": [[], ["one", "test:two"]]}"#,
        )
        .expect("biome");
        data.insert(
            "data/minecraft/tags/block/deep/b.json",
            r##"{"values": ["stone", "#other", {"id": "test:c", "required": false}]}"##,
        )
        .expect("tag");
        assert_eq!(
            data.biomes["test:a"],
            [vec![], vec!["minecraft:one".to_owned(), "test:two".into()]]
        );
        assert_eq!(
            data.block_tags["minecraft:deep/b"],
            ["minecraft:stone", "#minecraft:other", "test:c"]
        );
        assert!(!wanted("data/minecraft/recipe/x.json"));
    }

    #[test]
    fn biomes_keep_their_first_position() {
        let report = r#"{"biomes": [{"biome": "b"}, {"biome": "a"}, {"biome": "b"}]}"#;
        assert_eq!(
            biome_order(report).expect("order"),
            ["minecraft:b", "minecraft:a"]
        );
    }
}
