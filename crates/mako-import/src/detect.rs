use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::env::Env;
use crate::packs::Reads;
use crate::reader::{read_text, valid_name};
use crate::report::{Client, Install, Support};

const LEGACY_VERSION: &str = "1.8.9";

struct DawnProfile {
    id: String,
    version: Option<String>,
    sync_group: Option<String>,
    modified: Option<SystemTime>,
}

pub fn detect(env: &Env) -> Vec<Install> {
    let mut found = Vec::new();
    found.extend(lunar(env));
    found.extend(dawn(env));
    found.extend(feather(env));
    found.extend(badlion(env));
    found.extend(labymod(env));
    found.extend(vanilla(env));
    found
}

fn install(client: Client, game_dir: PathBuf) -> Install {
    Install {
        client,
        game_dir,
        shared_dir: None,
        profile: None,
        minecraft_version: None,
        support: Support::Supported,
        other_games: Vec::new(),
    }
}

fn lunar(env: &Env) -> Option<Install> {
    let root = env.home.as_ref()?.join(".lunarclient");
    if !root.is_dir() {
        return None;
    }
    let mut found = install(Client::Lunar, root);
    found.shared_dir = env.vanilla_minecraft();
    Some(found)
}

fn dawn_profiles(profiles: &Path) -> Vec<DawnProfile> {
    let Ok(entries) = std::fs::read_dir(profiles) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Some(id) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !valid_name(&id) {
            continue;
        }
        let file = entry.path().join("profile.json");
        let Ok(text) = read_text(&file) else {
            continue;
        };
        let value = serde_json::from_str::<Value>(&text).unwrap_or_default();
        let version = value
            .pointer("/profile/minecraftVersion")
            .or_else(|| value.get("minecraftVersion"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let modified = std::fs::metadata(&file)
            .and_then(|meta| meta.modified())
            .ok();
        found.push(DawnProfile {
            id,
            version,
            sync_group: dawn_sync_group(&value),
            modified,
        });
    }
    found
}

/// The Auto Sync group a Dawn profile belongs to. Its members share one game folder.
fn dawn_sync_group(profile: &Value) -> Option<String> {
    let membership = profile.pointer("/profile/settings/autoSyncMembership")?;
    if membership.get("kind")?.as_str()? != "Member" {
        return None;
    }
    let group = membership.get("groupId")?.as_str()?;
    valid_name(group).then(|| group.to_string())
}

/// Auto Sync moves the game folder out of the profile, so `.minecraft` is only used without a group folder.
fn dawn_game_dir(root: &Path, profile: &DawnProfile) -> PathBuf {
    profile
        .sync_group
        .as_ref()
        .map(|group| root.join("auto-sync").join("groups").join(group))
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| root.join("profiles").join(&profile.id).join(".minecraft"))
}

fn dawn(env: &Env) -> Option<Install> {
    let root = env.config_base()?.join(".dawn");
    let profiles = root.join("profiles");
    let all = dawn_profiles(&profiles);
    let rank = |profile: &DawnProfile| {
        (
            has_settings(&dawn_game_dir(&root, profile)),
            profile.version.as_deref() == Some(LEGACY_VERSION),
            profile.modified,
        )
    };
    let best = all
        .iter()
        .max_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.id.cmp(&b.id)))?;
    let mut found = install(Client::Dawn, dawn_game_dir(&root, best));
    found.profile = Some(best.id.clone());
    found.minecraft_version = best.version.clone();
    found.other_games = all
        .iter()
        .filter(|profile| profile.id != best.id)
        .map(|profile| {
            (
                dawn_game_dir(&root, profile),
                Reads::of_version(profile.version.as_deref()),
            )
        })
        .collect();
    Some(found)
}

fn has_settings(game_dir: &Path) -> bool {
    game_dir.join("options.txt").is_file() || game_dir.join("feather").is_dir()
}

fn feather_game_dir(launcher: &Path) -> Option<PathBuf> {
    let text = read_text(&launcher.join("settings.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let path = PathBuf::from(value.get("mcPath")?.as_str()?.trim());
    path.is_absolute().then_some(path)
}

fn feather(env: &Env) -> Option<Install> {
    let launcher = env.config_base()?.join(".feather");
    let vanilla = env.vanilla_minecraft();
    let game_dir = feather_game_dir(&launcher)
        .filter(|_| launcher.is_dir())
        .or_else(|| vanilla.filter(|dir| launcher.is_dir() || dir.join("feather").is_dir()))?;
    has_settings(&game_dir).then(|| install(Client::Feather, game_dir))
}

fn badlion(env: &Env) -> Option<Install> {
    let game_dir = env.vanilla_minecraft()?;
    let markers = [
        env.config_base().map(|base| base.join(".badlion")),
        env.config_base().map(|base| base.join("Badlion Client")),
        Some(game_dir.join("bac")),
    ];
    markers
        .into_iter()
        .flatten()
        .any(|path| path.is_dir())
        .then(|| install(Client::Badlion, game_dir))
}

fn labymod(env: &Env) -> Option<Install> {
    let game_dir = env.vanilla_minecraft()?;
    let found = ["LabyMod", "labymod-neo"]
        .iter()
        .any(|name| game_dir.join(name).is_dir());
    found.then(|| install(Client::Labymod, game_dir))
}

fn vanilla(env: &Env) -> Option<Install> {
    let dir = env.vanilla_minecraft()?;
    dir.join("options.txt")
        .is_file()
        .then(|| install(Client::Vanilla, dir))
}
