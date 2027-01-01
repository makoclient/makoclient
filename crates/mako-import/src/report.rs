use std::path::PathBuf;

use mako_mods::{CrosshairPixels, Placement, SettingValue};
use serde::Serialize;

use crate::packs::{PackDirs, PackImport, Reads};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Client {
    Lunar,
    Dawn,
    Feather,
    Badlion,
    Labymod,
    Vanilla,
}

impl Client {
    pub const ALL: [Self; 6] = [
        Self::Lunar,
        Self::Dawn,
        Self::Feather,
        Self::Badlion,
        Self::Labymod,
        Self::Vanilla,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Lunar => "Lunar Client",
            Self::Dawn => "Dawn",
            Self::Feather => "Feather Client",
            Self::Badlion => "Badlion Client",
            Self::Labymod => "LabyMod",
            Self::Vanilla => "Minecraft",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Lunar => "lunar",
            Self::Dawn => "dawn",
            Self::Feather => "feather",
            Self::Badlion => "badlion",
            Self::Labymod => "labymod",
            Self::Vanilla => "vanilla",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|client| client.id() == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Supported,
    NotSupportedYet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub client: Client,
    pub game_dir: PathBuf,
    pub shared_dir: Option<PathBuf>,
    pub profile: Option<String>,
    pub minecraft_version: Option<String>,
    pub support: Support,
    pub(crate) other_games: Vec<(PathBuf, Reads)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModChange {
    pub id: &'static str,
    pub enabled: Option<bool>,
    pub placement: Option<Placement>,
    pub crosshair: Option<CrosshairPixels>,
    pub settings: Vec<(&'static str, SettingValue)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerImport {
    pub name: String,
    pub address: String,
    pub accept_textures: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "mod", rename_all = "snake_case")]
pub enum Reason {
    NoMakoMod,
    NoEquivalent,
    NotAllowed,
    NeedsCheck(&'static str),
    KeyCodesUnknown,
    KeyBindsSkipped,
    ReservedKey,
    NotSupportedYet,
    TooLarge,
    Unreadable,
    Refused,
    BadFormat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unmapped {
    pub item: String,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportReport {
    pub client: Client,
    pub profile: Option<String>,
    pub minecraft_version: Option<String>,
    pub option_lines: Vec<String>,
    pub mod_changes: Vec<ModChange>,
    pub sounds: Vec<(String, f32)>,
    pub servers: Vec<ServerImport>,
    pub unmapped: Vec<Unmapped>,
    pub packs: Vec<PackImport>,
    pub pack_dirs: PackDirs,
}

impl ImportReport {
    pub(crate) fn new(install: &Install) -> Self {
        Self {
            client: install.client,
            profile: install.profile.clone(),
            minecraft_version: install.minecraft_version.clone(),
            option_lines: Vec::new(),
            mod_changes: Vec::new(),
            sounds: Vec::new(),
            servers: Vec::new(),
            unmapped: Vec::new(),
            packs: Vec::new(),
            pack_dirs: PackDirs::default(),
        }
    }
}

pub(crate) fn note(item: &str, reason: Reason) -> Unmapped {
    Unmapped {
        item: item.to_string(),
        reason,
    }
}

pub(crate) fn set_setting(
    changes: &mut Vec<ModChange>,
    id: &'static str,
    key: &'static str,
    value: SettingValue,
) {
    let change = change_for(changes, id);
    match change.settings.iter_mut().find(|(known, _)| *known == key) {
        Some(entry) => entry.1 = value,
        None => change.settings.push((key, value)),
    }
}

pub(crate) fn enable_all(changes: &mut Vec<ModChange>, ids: &[&'static str]) {
    for &id in ids {
        let change = change_for(changes, id);
        if change.enabled.is_none() {
            change.enabled = Some(true);
        }
    }
}

pub(crate) fn change_for<'a>(
    changes: &'a mut Vec<ModChange>,
    id: &'static str,
) -> &'a mut ModChange {
    let index = match changes.iter().position(|change| change.id == id) {
        Some(index) => index,
        None => {
            changes.push(ModChange {
                id,
                enabled: None,
                placement: None,
                crosshair: None,
                settings: Vec::new(),
            });
            changes.len() - 1
        }
    };
    &mut changes[index]
}
