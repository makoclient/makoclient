use std::path::Path;

use serde_json::{Map, Value};

use crate::hud::Screen;
use crate::mods::{Column, RawMod, map_mods};
use crate::options::{self, KeyMode};
use crate::packs::{self, Reads};
use crate::reader::{Scan, read_text, valid_name};
use crate::report::{Client, ImportReport, Install, Reason, Unmapped, enable_all, note};
use crate::servers;

const DEFAULT_PROFILE: &str = "default";
const LEGACY_VERSION: &str = "1.8.9";
const OPTION_FILES: &[&str] = &["feather/mc_options_v2.txt", "options.txt"];

pub(crate) fn import(install: &Install, report: &mut ImportReport) {
    let mut scan = Scan::default();
    let game = install.game_dir.as_path();
    let config = game.join("feather").join("configuration");
    let name = current_profile(&config);
    let label = format!("feather/configuration/profiles/{name}.json");
    let file = config.join("profiles").join(format!("{name}.json"));
    if let Some(Value::Object(mods)) = scan.json(&file, &label) {
        let raws = raw_mods(&mods, &mut scan.unmapped);
        let (changes, unmapped) = map_mods(&raws, Column::Dawn, Screen::default());
        report.mod_changes = changes;
        scan.unmapped.extend(unmapped);
    }

    let keys_allowed = install.client == Client::Feather
        || install.minecraft_version.as_deref() == Some(LEGACY_VERSION);
    let newest = OPTION_FILES
        .iter()
        .filter_map(|name| {
            let path = game.join(name);
            let pairs = options::parse_pairs(&scan.text(&path, name)?);
            let modified = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok();
            Some((written_by_game(&pairs), modified, pairs))
        })
        .max_by_key(|(by_game, modified, _)| (*by_game, *modified));
    if let Some((_, _, pairs)) = newest {
        let mode = if keys_allowed {
            options::key_mode(&pairs)
        } else {
            KeyMode::Skip
        };
        let mapped = options::map_options(&pairs, mode);
        report.option_lines = mapped.lines;
        report.sounds = mapped.sounds;
        enable_all(&mut report.mod_changes, &mapped.enable);
        scan.unmapped.extend(mapped.unmapped);
    }
    report.servers = servers::read_first(&mut scan, &[(game, "servers.dat")]);
    let reads = match install.client {
        Client::Feather => Reads::Both,
        _ => Reads::of_version(install.minecraft_version.as_deref()),
    };
    packs::scan(game, reads, &mut report.packs, &mut scan.unmapped);
    let mut others = Vec::new();
    for (dir, reads) in &install.other_games {
        packs::scan(dir, *reads, &mut report.packs, &mut scan.unmapped);
        let path = dir.join("options.txt");
        if let Some(text) = scan.text(&path, "options.txt") {
            others.push(options::parse_pairs(&text));
        }
    }
    options::add_enabled_packs(&mut report.option_lines, &others);
    report.unmapped.extend(scan.unmapped);
}

/// The Dawn launcher writes a short `options.txt` before each start. The game's own files also have a version or
/// key binds, so they win over that one even when they are older.
fn written_by_game(pairs: &[(String, String)]) -> bool {
    pairs
        .iter()
        .any(|(key, _)| key == "version" || key.starts_with("key_"))
}

fn current_profile(config: &Path) -> String {
    read_text(&config.join("current.profile"))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|name| valid_name(name))
        .unwrap_or_else(|| DEFAULT_PROFILE.to_string())
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(on) => Some(on.to_string()),
        _ => None,
    }
}

fn flag(value: Option<&Value>) -> Option<bool> {
    match text(value?)?.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn float(value: Option<&Value>) -> Option<f32> {
    text(value?)?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
}

fn raw_mods(mods: &Map<String, Value>, unmapped: &mut Vec<Unmapped>) -> Vec<RawMod> {
    let mut raws = Vec::new();
    for (id, value) in mods {
        let Some(entry) = value.as_object() else {
            continue;
        };
        for (field, setting) in entry {
            let numeric = text(setting).is_some_and(|t| t.trim().parse::<i32>().is_ok());
            if field.starts_with("key") && numeric {
                unmapped.push(note(&format!("{id}.{field}"), Reason::KeyCodesUnknown));
            }
        }
        raws.push(RawMod {
            id: id.clone(),
            enabled: flag(entry.get("enabled")),
            anchor: entry.get("hudAnchor").and_then(text),
            x: float(entry.get("hudRelativeX")),
            y: float(entry.get("hudRelativeY")),
            scale: float(entry.get("hudScale")),
            options: Map::new(),
            children: Vec::new(),
        });
    }
    raws
}
