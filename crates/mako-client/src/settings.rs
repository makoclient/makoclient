use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use mako_audio::{Category, Volumes};
use serde::{Deserialize, Serialize};

use crate::cosmetics::CapeChoice;
use crate::v774_settings::{ModernOptions, VOLUMES};

const MAX_SETTINGS_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub sound: BTreeMap<String, f32>,
    #[serde(default)]
    pub cape: CapeChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hat: Option<String>,
    #[serde(default)]
    pub screenshot_publish: bool,
    /// Whether `sound` was brought into the volumes of options.txt, which both versions read.
    #[serde(default)]
    pub sound_shared: bool,
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

impl Settings {
    pub fn load(path: Option<&Path>) -> Self {
        let Some(path) = path else {
            return Self::default();
        };
        mako_mods::settle(path);
        let text = match std::fs::metadata(path) {
            Ok(meta) if meta.len() <= MAX_SETTINGS_BYTES => std::fs::read_to_string(path),
            Ok(_) => {
                log::warn!("{} is too large; using default settings", path.display());
                return Self::default();
            }
            Err(_) => return Self::default(),
        };
        match text
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Self>(&t).map_err(|e| e.to_string()))
        {
            Ok(settings) => settings,
            Err(error) => {
                log::warn!("cannot read {}: {error}", path.display());
                Self::default()
            }
        }
    }

    pub fn save(&self, path: Option<&Path>) -> std::io::Result<()> {
        let Some(path) = path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        mako_mods::settle(path);
        let temp = path.with_extension("json.tmp");
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(temp, path)
    }

    pub fn save_later(&self, path: Option<&Path>) {
        let Some(path) = path else {
            return;
        };
        match serde_json::to_vec_pretty(self) {
            Ok(bytes) => mako_mods::save_behind(path, bytes),
            Err(error) => log::warn!("cannot save settings: {error}"),
        }
    }

    /// Once: each volume becomes the quieter of the two that the versions kept apart, so that
    /// nothing the player turned down comes back. True when `options` changed.
    pub fn share_sound(&mut self, options: &mut ModernOptions) -> bool {
        if std::mem::replace(&mut self.sound_shared, true) {
            return false;
        }
        let before = options.clone();
        for (setting, category) in VOLUMES {
            if let Some(category) = category
                && let Some(&volume) = self.sound.get(category.name())
            {
                options.set(setting, options.get(setting).min(volume));
            }
        }
        *options != before
    }

    pub fn capture_sound(&mut self, volumes: &Volumes) {
        for category in Category::ALL {
            self.sound
                .insert(category.name().to_string(), volumes.get(category));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mako-settings-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn shared(mut settings: Settings) -> Volumes {
        let mut options = ModernOptions::default();
        settings.share_sound(&mut options);
        let volumes = Volumes::default();
        options.apply_volumes(&volumes);
        volumes
    }

    #[test]
    fn the_first_share_keeps_the_quieter_volume_and_happens_once() {
        use crate::v774_settings::Setting;

        let mut settings = Settings::default();
        settings.sound.insert("master".into(), 1.0);
        settings.sound.insert("music".into(), 0.0);
        let mut options = ModernOptions::default();
        options.set(Setting::VolumeMaster, 0.5);
        assert!(settings.share_sound(&mut options));
        assert_eq!(options.get(Setting::VolumeMaster), 0.5);
        assert_eq!(options.get(Setting::VolumeMusic), 0.0);
        options.set(Setting::VolumeMusic, 0.75);
        assert!(!settings.share_sound(&mut options));
        assert_eq!(options.get(Setting::VolumeMusic), 0.75);
    }

    #[test]
    fn volumes_round_trip_through_the_file() {
        let dir = scratch("roundtrip");
        let path = dir.join("settings.json");
        let volumes = Volumes::default();
        volumes.set(Category::Music, 0.25);
        volumes.set(Category::Block, 0.0);
        let mut settings = Settings::default();
        settings.capture_sound(&volumes);
        settings.save(Some(&path)).unwrap();

        let loaded = Settings::load(Some(&path));
        let restored = shared(loaded);
        assert_eq!(restored.get(Category::Music), 0.25);
        assert_eq!(restored.get(Category::Block), 0.0);
        assert_eq!(restored.get(Category::Master), 1.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_cape_choice_round_trips_through_the_file() {
        let dir = scratch("cape");
        let path = dir.join("settings.json");
        assert_eq!(Settings::load(Some(&path)).cape, CapeChoice::NONE);
        let settings = Settings {
            cape: CapeChoice::MAKO_BETA,
            ..Settings::default()
        };
        settings.save(Some(&path)).unwrap();
        assert_eq!(Settings::load(Some(&path)).cape, CapeChoice::MAKO_BETA);
        std::fs::write(&path, r#"{"cape":"contributor"}"#).unwrap();
        let old_name = Settings::load(Some(&path)).cape;
        assert_eq!(old_name.item().as_deref(), Some("mako_contributor"));
        std::fs::write(&path, r#"{"cape":"later_cape"}"#).unwrap();
        let later = Settings::load(Some(&path)).cape;
        assert_eq!(later.item().as_deref(), Some("later_cape"));
        std::fs::write(&path, r#"{"cape":"Not a cape!"}"#).unwrap();
        assert_eq!(Settings::load(Some(&path)).cape, CapeChoice::NONE);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn screenshot_publish_is_off_unless_the_file_turns_it_on() {
        let dir = scratch("publish");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        assert!(!Settings::load(Some(&path)).screenshot_publish);
        std::fs::write(&path, r#"{"sound":{}}"#).unwrap();
        assert!(!Settings::load(Some(&path)).screenshot_publish);
        std::fs::write(&path, r#"{"screenshot_publish":true}"#).unwrap();
        assert!(Settings::load(Some(&path)).screenshot_publish);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unknown_keys_survive_a_save() {
        let dir = scratch("unknown");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"video":{"fov":90},"sound":{"music":0.5}}"#).unwrap();
        let mut settings = Settings::load(Some(&path));
        settings.sound.insert("master".into(), 0.5);
        settings.save(Some(&path)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"fov\": 90"));
        assert!(text.contains("\"master\": 0.5"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_broken_or_hostile_files_give_defaults() {
        let dir = scratch("broken");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        assert_eq!(Settings::load(Some(&path)), Settings::default());
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(Settings::load(Some(&path)), Settings::default());
        std::fs::write(&path, r#"{"sound":{"music":"loud"}}"#).unwrap();
        assert_eq!(Settings::load(Some(&path)), Settings::default());
        assert_eq!(Settings::load(None), Settings::default());
        let mut hostile = Settings::default();
        hostile.sound.insert("music".into(), f32::MAX);
        hostile.sound.insert("block".into(), -4.0);
        let volumes = shared(hostile);
        assert_eq!(volumes.get(Category::Music), 1.0);
        assert_eq!(volumes.get(Category::Block), 0.0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
