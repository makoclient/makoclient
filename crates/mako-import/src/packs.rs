use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::report::{Reason, Unmapped, note};

pub(crate) const PACK_FOLDER: &str = "resourcepacks";
pub(crate) const MAX_PACK_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub(crate) const MAX_PACKS: usize = 128;
const MAX_NAME_CHARS: usize = 128;
const MAX_ENTRIES: usize = 1024;
const ZIP_MAGIC: [u8; 2] = *b"PK";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackDirs {
    pub legacy: Option<PathBuf>,
    pub modern: Option<PathBuf>,
}

impl PackDirs {
    pub(crate) fn targets(&self, pack: &PackImport) -> Vec<PathBuf> {
        let mut targets: Vec<PathBuf> = Vec::new();
        for (wanted, dir) in [(pack.legacy, &self.legacy), (pack.modern, &self.modern)] {
            if let Some(dir) = dir.as_ref().filter(|_| wanted) {
                let target = dir.join(&pack.name);
                if !targets.contains(&target) {
                    targets.push(target);
                }
            }
        }
        targets
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reads {
    Legacy,
    Modern,
    Both,
}

impl Reads {
    pub fn of_version(version: Option<&str>) -> Self {
        let Some(version) = version else {
            return Self::Both;
        };
        let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
        match (parts.next().flatten(), parts.next().flatten()) {
            (Some(1), Some(minor)) if minor < 13 => Self::Legacy,
            (Some(_), _) => Self::Modern,
            _ => Self::Both,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackImport {
    pub name: String,
    pub from: PathBuf,
    pub legacy: bool,
    pub modern: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CreatedPack {
    pub path: PathBuf,
    pub size: u64,
}

pub(crate) fn valid_pack_file(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zip")
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.starts_with('.')
        && !name.contains("..")
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

fn is_zip(path: &Path) -> bool {
    let mut magic = [0; 2];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok_and(|()| magic == ZIP_MAGIC)
}

pub(crate) fn scan(
    game_dir: &Path,
    reads: Reads,
    packs: &mut Vec<PackImport>,
    unmapped: &mut Vec<Unmapped>,
) {
    let Ok(entries) = std::fs::read_dir(game_dir.join(PACK_FOLDER)) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().take(MAX_ENTRIES).collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let legacy = reads != Reads::Modern;
    let modern = reads != Reads::Legacy;
    for entry in entries {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if entry.path().join("pack.mcmeta").is_file() {
                add_note(unmapped, &name, Reason::NotSupportedYet);
            }
            continue;
        }
        if !kind.is_file() || !valid_pack_file(&name) {
            continue;
        }
        if let Some(known) = packs
            .iter_mut()
            .find(|known| known.name.eq_ignore_ascii_case(&name))
        {
            known.legacy |= legacy;
            known.modern |= modern;
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.len() > MAX_PACK_BYTES {
            add_note(unmapped, &name, Reason::TooLarge);
            continue;
        }
        if packs.len() >= MAX_PACKS || !is_zip(&entry.path()) {
            continue;
        }
        packs.push(PackImport {
            name,
            from: entry.path(),
            legacy,
            modern,
        });
    }
}

fn add_note(unmapped: &mut Vec<Unmapped>, name: &str, reason: Reason) {
    let item = note(&format!("{PACK_FOLDER}/{name}"), reason);
    if !unmapped.contains(&item) {
        unmapped.push(item);
    }
}

pub(crate) fn size_of(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MAX_PACK_BYTES).then_some(meta.len())
}

pub(crate) fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    let (Some(dir), Some(name)) = (to.parent(), to.file_name()) else {
        return Err(std::io::Error::other("the path has no file name"));
    };
    if to.symlink_metadata().is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::create_dir_all(dir)?;
    let mut temp_name = name.to_os_string();
    temp_name.push(".import-tmp");
    let temp = dir.join(temp_name);
    let result = File::open(from).and_then(|source| {
        let mut file = File::create(&temp)?;
        if std::io::copy(&mut source.take(MAX_PACK_BYTES + 1), &mut file)? > MAX_PACK_BYTES {
            return Err(std::io::Error::other("the pack is too large"));
        }
        file.flush()?;
        drop(file);
        std::fs::rename(&temp, to)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

pub(crate) fn remove_created(created: &CreatedPack) {
    let path = &created.path;
    let ours = path.is_absolute()
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|dir| dir == PACK_FOLDER)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(valid_pack_file)
        && path
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() == created.size);
    if ours {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn only_small_zip_files_are_found_and_both_folders_merge() {
        let tmp = TempDir::new();
        tmp.write("a/resourcepacks/Fine.zip", "PK-one");
        tmp.write("a/resourcepacks/notes.txt", "PK");
        tmp.write("a/resourcepacks/Broken.zip", "no");
        tmp.write("a/resourcepacks/Folder/pack.mcmeta", "{}");
        tmp.write("b/resourcepacks/fine.zip", "PK-two");
        let (mut packs, mut unmapped) = (Vec::new(), Vec::new());
        scan(&tmp.0.join("a"), Reads::Legacy, &mut packs, &mut unmapped);
        assert_eq!(packs.len(), 1);
        assert!(packs[0].legacy && !packs[0].modern);
        scan(&tmp.0.join("b"), Reads::Modern, &mut packs, &mut unmapped);
        assert_eq!(packs.len(), 1);
        assert!(packs[0].legacy && packs[0].modern);
        assert_eq!(
            unmapped,
            [note("resourcepacks/Folder", Reason::NotSupportedYet)]
        );
    }

    #[test]
    fn versions_decide_which_game_reads_a_pack() {
        assert_eq!(Reads::of_version(Some("1.8.9")), Reads::Legacy);
        assert_eq!(Reads::of_version(Some("1.21.11")), Reads::Modern);
        assert_eq!(Reads::of_version(Some("26.2")), Reads::Modern);
        assert_eq!(Reads::of_version(Some("latest")), Reads::Both);
        assert_eq!(Reads::of_version(None), Reads::Both);
    }

    #[test]
    fn a_copy_never_replaces_and_undo_removes_only_that_file() {
        let tmp = TempDir::new();
        tmp.write("from/Pack.zip", "PK-new");
        let from = tmp.0.join("from/Pack.zip");
        let to = tmp.0.join("mc/resourcepacks/Pack.zip");
        copy(&from, &to).unwrap();
        assert!(copy(&from, &to).is_err());
        let changed = CreatedPack {
            path: to.clone(),
            size: 1,
        };
        remove_created(&changed);
        assert!(to.is_file());
        remove_created(&CreatedPack {
            path: from.clone(),
            size: 6,
        });
        assert!(from.is_file());
        remove_created(&CreatedPack {
            path: to.clone(),
            size: 6,
        });
        assert!(!to.exists());
    }
}
