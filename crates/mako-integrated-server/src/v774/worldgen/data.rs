//! Worldgen JSON read at runtime from the player's own game jar (or an unpacked data folder).
//! Nothing from the game is stored in this repository.

use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use serde_json::Value;

const PREFIX: &str = "data/minecraft/worldgen/";

/// The worldgen registries the terrain shape needs, keyed by full id (`minecraft:overworld/depth`).
#[derive(Debug, Default, Clone)]
pub struct WorldgenData {
    pub noise_settings: HashMap<String, Value>,
    pub density_functions: HashMap<String, Value>,
    pub noises: HashMap<String, Value>,
}

impl WorldgenData {
    /// Reads `data/minecraft/worldgen/{noise_settings,density_function,noise}/**.json` from a client
    /// or server jar. A server "bundler" jar is opened through the jar it carries inside.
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
            let Some(rest) = name.strip_prefix(PREFIX) else {
                continue;
            };
            if !rest.ends_with(".json") {
                continue;
            }
            let mut text = String::new();
            entry
                .read_to_string(&mut text)
                .map_err(|e| format!("{name}: {e}"))?;
            data.insert(rest, &text)?;
        }
        if data.noise_settings.is_empty() {
            if let Some(inner) = nested {
                let mut entry = zip.by_name(&inner).map_err(|e| e.to_string())?;
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                return Self::from_zip(Cursor::new(bytes));
            }
            return Err("no data/minecraft/worldgen/noise_settings in the jar".into());
        }
        Ok(data)
    }

    /// Reads an unpacked folder that contains `data/minecraft/worldgen/`.
    pub fn from_dir(root: &Path) -> Result<Self, String> {
        let mut data = Self::default();
        data.overlay_dir(root)?;
        Ok(data)
    }

    /// Adds or replaces entries from a folder that contains `data/minecraft/worldgen/` (a data pack).
    pub fn overlay_dir(&mut self, root: &Path) -> Result<(), String> {
        let base = root.join(PREFIX);
        let mut stack = vec![base.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "json") {
                    let Ok(rel) = path.strip_prefix(&base) else {
                        continue;
                    };
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    let text = std::fs::read_to_string(&path)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    self.insert(&rel, &text)?;
                }
            }
        }
        Ok(())
    }

    fn insert(&mut self, rel: &str, text: &str) -> Result<(), String> {
        let Some((kind, file)) = rel.split_once('/') else {
            return Ok(());
        };
        let map = match kind {
            "noise_settings" => &mut self.noise_settings,
            "density_function" => &mut self.density_functions,
            "noise" => &mut self.noises,
            _ => return Ok(()),
        };
        let id = format!("minecraft:{}", file.trim_end_matches(".json"));
        let value: Value = serde_json::from_str(text).map_err(|e| format!("{rel}: {e}"))?;
        map.insert(id, value);
        Ok(())
    }
}

/// `foo` and `minecraft:foo` name the same thing.
pub fn full_id(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}
