use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use base64::Engine;
use mako_import::{
    Applied, Backup, Client, Env, HintState, IconSearch, ImportPlan, Install, PackDirs, Player,
    Support,
};
use serde::Serialize;

use crate::download;

const MODERN_VERSION: &str = "1.21.11";

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Source {
    pub source: Client,
    pub label: &'static str,
    pub profile: Option<String>,
    pub minecraft_version: Option<String>,
    pub supported: bool,
    pub icon: Option<String>,
}

const DISCORD_URL: &str = "https://discord.gg/nRaSdfs26F";

/// Opens the Mako Discord invite in the browser so players can ask for missing clients.
pub fn open_discord() -> std::io::Result<()> {
    crate::crash::spawn_opener(std::ffi::OsStr::new(DISCORD_URL))
}

fn config_dir() -> Result<PathBuf, String> {
    mako_mods::config_dir().ok_or_else(|| "Could not find the Mako settings folder.".to_string())
}

static LAUNCHER_MINECRAFT_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_launcher_minecraft_dir(dir: PathBuf) {
    let _ = LAUNCHER_MINECRAFT_DIR.set(dir);
}

fn env() -> Env {
    let mut env = Env::from_process();
    env.launcher_minecraft_dir = LAUNCHER_MINECRAFT_DIR.get().cloned();
    env
}

fn icon_data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

pub fn detect() -> Vec<Source> {
    let search = IconSearch::from_process();
    let cache = config_dir().ok().map(|dir| dir.join("client-icons"));
    mako_import::detect(&env())
        .iter()
        .map(|install| {
            let supported = install.support == Support::Supported;
            let report = supported.then(|| mako_import::import(install));
            let icon = mako_import::cached_client_icon(install.client, &search, cache.as_deref())
                .map(|png| icon_data_url(&png));
            Source {
                icon,
                source: install.client,
                label: install.client.name(),
                profile: report
                    .as_ref()
                    .and_then(|report| report.profile.clone())
                    .or_else(|| install.profile.clone()),
                minecraft_version: install.minecraft_version.clone(),
                supported,
            }
        })
        .collect()
}

fn find(source: &str) -> Result<Install, String> {
    let client = Client::from_id(source).ok_or("That client is not known.")?;
    mako_import::detect(&env())
        .into_iter()
        .find(|install| install.client == client && install.support == Support::Supported)
        .ok_or_else(|| format!("{} was not found on this computer.", client.name()))
}

fn pack_dir(own_dir: &Path, version_id: &str) -> PathBuf {
    download::game_dir(own_dir, version_id).resource_pack_dir()
}

fn pack_dirs() -> PackDirs {
    let Some(own_dir) = LAUNCHER_MINECRAFT_DIR.get() else {
        return PackDirs::default();
    };
    PackDirs {
        legacy: Some(pack_dir(own_dir, mako_assets::GAME_VERSION)),
        modern: Some(pack_dir(own_dir, MODERN_VERSION)),
    }
}

pub fn preview(source: &str, player: &Player) -> Result<ImportPlan, String> {
    let mut report = mako_import::import(&find(source)?);
    report.pack_dirs = pack_dirs();
    mako_import::preview(&report, &config_dir()?, player).map_err(|error| error.to_string())
}

pub fn apply(
    source: &str,
    selected: &[String],
    player: &Player,
    client_running: bool,
) -> Result<Applied, String> {
    let mut plan = preview(source, player)?;
    plan.select_only(selected);
    let dir = config_dir()?;
    let applied = mako_import::apply(&plan, &dir, player, client_running)
        .map_err(|error| error.to_string())?;
    if applied.backup.is_some() {
        let _ = mako_import::mark_hint(&dir, HintState::Imported);
    }
    Ok(applied)
}

pub fn hint() -> HintState {
    config_dir().map_or(HintState::Shown, |dir| mako_import::load_hint(&dir))
}

pub fn mark_hint(state: HintState) -> Result<(), String> {
    mako_import::mark_hint(&config_dir()?, state).map_err(|error| error.to_string())
}

pub fn undo(backup_id: &str, client_running: bool) -> Result<Backup, String> {
    mako_import::undo(&config_dir()?, backup_id, client_running).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_serialize_with_short_ids() {
        let source = Source {
            source: Client::Lunar,
            label: Client::Lunar.name(),
            profile: Some("pvp".into()),
            minecraft_version: None,
            supported: true,
            icon: None,
        };
        assert_eq!(
            serde_json::to_value(&source).ok(),
            Some(serde_json::json!({
                "source": "lunar",
                "label": "Lunar Client",
                "profile": "pvp",
                "minecraft_version": null,
                "supported": true,
                "icon": null,
            }))
        );
        assert!(find("../lunar").is_err());
    }

    #[test]
    fn icons_become_png_data_urls() {
        assert_eq!(icon_data_url(&[1, 2, 3]), "data:image/png;base64,AQID");
    }
}
