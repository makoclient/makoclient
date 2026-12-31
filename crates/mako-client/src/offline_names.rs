use std::fs;
use std::path::{Path, PathBuf};

use mako_peakstone::mods::Folders;
use mako_peakstone::{package, store};

pub const SWITCH_MOD_ID: &str = "offline-accounts";
pub const MAX_NAME_CHARS: usize = 16;
pub const MAX_SAVED: usize = 6;
pub const FILE_NAME: &str = "offline-names.json";

const MIN_NAME_CHARS: usize = 3;

pub fn is_valid(name: &str) -> bool {
    (MIN_NAME_CHARS..=MAX_NAME_CHARS).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn may_use(signed_in: bool) -> bool {
    signed_in || cfg!(any(debug_assertions, feature = "dev"))
}

pub fn mod_installed(config_dir: &Path) -> bool {
    let folders = Folders::at(&config_dir.join("peakstone"));
    let stored = [&folders.local, &folders.mods]
        .into_iter()
        .flat_map(|root| entries(root))
        .any(|game| holds_package(&game.join(SWITCH_MOD_ID)));
    stored
        || entries(&folders.drop)
            .filter(|file| is_package(file))
            .filter_map(|file| fs::read(file).ok())
            .filter_map(|bytes| package::verify_local(bytes).ok())
            .any(|found| found.manifest.id == SWITCH_MOD_ID)
}

fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
}

fn holds_package(dir: &Path) -> bool {
    entries(dir).any(|file| is_package(&file))
}

fn is_package(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mpk"))
}

fn position(names: &[String], name: &str) -> Option<usize> {
    names.iter().position(|n| n.eq_ignore_ascii_case(name))
}

#[derive(Debug, Default)]
pub struct OfflineNames {
    names: Vec<String>,
    active: Option<String>,
    path: Option<PathBuf>,
}

impl OfflineNames {
    pub fn load(path: Option<PathBuf>) -> Self {
        let saved: Vec<String> = path
            .as_deref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut names = Vec::new();
        for name in saved {
            if is_valid(&name) && position(&names, &name).is_none() {
                names.push(name);
            }
        }
        let extra = names.len().saturating_sub(MAX_SAVED);
        names.drain(..extra);
        Self {
            names,
            active: None,
            path,
        }
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn add(&mut self, name: &str) -> bool {
        let name = name.trim();
        if !is_valid(name) {
            return false;
        }
        if let Some(index) = position(&self.names, name) {
            return self.select(index);
        }
        if self.names.len() >= MAX_SAVED {
            self.names.remove(0);
        }
        self.names.push(name.to_owned());
        self.active = Some(name.to_owned());
        self.save();
        true
    }

    pub fn select(&mut self, index: usize) -> bool {
        let Some(name) = self.names.get(index) else {
            return false;
        };
        self.active = Some(name.clone());
        true
    }

    pub fn remove(&mut self, index: usize) {
        if index >= self.names.len() {
            return;
        }
        let removed = self.names.remove(index);
        if self.active.as_ref() == Some(&removed) {
            self.active = None;
        }
        self.save();
    }

    pub fn use_account(&mut self) {
        self.active = None;
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let written = serde_json::to_vec(&self.names)
            .map_err(std::io::Error::from)
            .and_then(|bytes| store::write_atomic(path, &bytes));
        if let Err(error) = written {
            log::warn!("cannot save the offline names: {error}");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Write;

    use super::*;

    fn package(id: &str) -> Vec<u8> {
        let manifest = serde_json::json!({
            "id": id,
            "name": "Test",
            "version": "1.0.0",
            "content_type": "mako_mod",
            "mako_api": 1,
            "game_versions": ["1.8.9"],
            "entry": "mod.wasm",
            "permissions": [],
        });
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in [
            ("manifest.json", manifest.to_string().into_bytes()),
            ("mod.wasm", b"\0asm\x01\0\0\0".to_vec()),
            ("icon.png", b"\x89PNG\r\n\x1a\n".to_vec()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn names_are_checked() {
        for good in ["Bob", "Steve", "Alex_01", "abcdefghijklmnop"] {
            assert!(is_valid(good), "{good}");
        }
        for bad in ["", "ab", "abcdefghijklmnopq", "Al ex", "Steve!", "Stév"] {
            assert!(!is_valid(bad), "{bad}");
        }
    }

    #[test]
    fn a_signed_in_player_may_always_use_a_name() {
        assert!(may_use(true));
        assert_eq!(may_use(false), cfg!(any(debug_assertions, feature = "dev")));
    }

    #[test]
    fn names_are_added_selected_and_removed() {
        let mut names = OfflineNames::default();
        assert!(!names.add("no"));
        assert!(names.names().is_empty());
        assert_eq!(names.active(), None);
        assert!(names.add("  Steve "));
        assert!(names.add("Alex"));
        assert_eq!(names.names(), ["Steve", "Alex"]);
        assert_eq!(names.active(), Some("Alex"));
        assert!(names.select(0));
        assert_eq!(names.active(), Some("Steve"));
        assert!(!names.select(2));
        assert_eq!(names.active(), Some("Steve"));
        names.use_account();
        assert_eq!(names.active(), None);
        assert!(names.select(1));
        names.remove(0);
        assert_eq!(names.active(), Some("Alex"));
        names.remove(5);
        names.remove(0);
        assert!(names.names().is_empty());
        assert_eq!(names.active(), None);
    }

    #[test]
    fn a_name_is_saved_once_in_any_case() {
        let mut names = OfflineNames::default();
        assert!(names.add("Steve"));
        assert!(names.add("Alex"));
        assert!(names.add("STEVE"));
        assert_eq!(names.names(), ["Steve", "Alex"]);
        assert_eq!(names.active(), Some("Steve"));
    }

    #[test]
    fn a_full_list_drops_the_oldest_name() {
        let mut names = OfflineNames::default();
        for n in 0..=MAX_SAVED {
            assert!(names.add(&format!("Steve{n}")));
        }
        assert_eq!(names.names().len(), MAX_SAVED);
        assert_eq!(names.names()[0], "Steve1");
        assert_eq!(names.active(), Some("Steve6"));
    }

    #[test]
    fn names_persist_but_the_active_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut names = OfflineNames::load(Some(path.clone()));
        assert!(names.names().is_empty());
        assert!(names.add("Steve"));
        assert!(names.add("Alex"));
        let mut again = OfflineNames::load(Some(path.clone()));
        assert_eq!(again.names(), ["Steve", "Alex"]);
        assert_eq!(again.active(), None);
        again.remove(0);
        assert_eq!(OfflineNames::load(Some(path.clone())).names(), ["Alex"]);
        fs::write(&path, br#"["Steve","x","steve","Alex"]"#).unwrap();
        assert_eq!(
            OfflineNames::load(Some(path.clone())).names(),
            ["Steve", "Alex"]
        );
        fs::write(&path, b"not json").unwrap();
        assert!(OfflineNames::load(Some(path)).names().is_empty());
    }

    #[test]
    fn the_mod_is_found_among_the_stored_packages() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!mod_installed(dir.path()));
        let folder = dir
            .path()
            .join("peakstone/local/1.21.11")
            .join(SWITCH_MOD_ID);
        fs::create_dir_all(&folder).unwrap();
        assert!(!mod_installed(dir.path()));
        fs::write(folder.join("1.0.0.mpk"), b"stored").unwrap();
        assert!(mod_installed(dir.path()));
    }

    #[test]
    fn the_mod_is_found_among_the_catalog_installs() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("peakstone/mods/1.8.9").join(SWITCH_MOD_ID);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("1.0.0.mpk"), b"stored").unwrap();
        assert!(mod_installed(dir.path()));
    }

    #[test]
    fn the_mod_is_found_in_the_drop_folder() {
        let dir = tempfile::tempdir().unwrap();
        let drop = dir.path().join("peakstone/add");
        fs::create_dir_all(&drop).unwrap();
        fs::write(drop.join("broken.mpk"), b"not a zip").unwrap();
        fs::write(drop.join("other.mpk"), package("other-mod")).unwrap();
        assert!(!mod_installed(dir.path()));
        fs::write(drop.join("mine.mpk"), package(SWITCH_MOD_ID)).unwrap();
        assert!(mod_installed(dir.path()));
    }
}
