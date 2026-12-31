//! The 1.21.11 resource pack stack: the packs the player enabled from the `resourcepacks` folder
//! (saved in options.txt, top to bottom as 1.8.9 saves them; the plain name or the vanilla `file/NAME`
//! form), with the packs the server pushed on top. The game's own files stay at the bottom; textures, models,
//! sounds, language and fonts are read through [`mako_assets::VersionJar`] and
//! [`mako_assets::AssetStore`], which ask the stack first.

use mako_assets::{AssetStore, MinecraftDir, ResourcePack};
use mako_client_base::game_options::GameOptions;
use mako_client_base::server_packs;
use mako_client_base::v774_settings::Setting;
use mako_render::mc_font::FilterOptions;

const FILE_PREFIX: &str = "file/";

/// The folder name an `options.txt` entry stands for. `vanilla` names no folder entry, and a
/// name that could leave the folder is refused. Built-in ids that are not in the folder are
/// skipped later, when the pack cannot be opened.
pub fn entry_name(entry: &str) -> Option<&str> {
    let name = entry.strip_prefix(FILE_PREFIX).unwrap_or(entry);
    let plain = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '\0'])
        && entry != "vanilla";
    plain.then_some(name)
}

/// The `options.txt` entry that enables a folder entry. The file is shared with the 1.8.9
/// client, which writes the plain name, so the plain name is what is saved; the vanilla form
/// `file/NAME` is still read.
pub fn option_entry(name: &str) -> String {
    name.to_string()
}

/// The `options.txt` ids of the packs the game carries as zips in its asset index.
pub const BUILTIN_IDS: [&str; 2] = ["high_contrast", "programmer_art"];

/// The game version whose asset index holds the built-in pack zips.
const GAME_VERSION: &str = "1.21.11";

/// A pack the game carries (`high_contrast`, `programmer_art`), read from its asset index.
pub fn builtin_pack(store: &AssetStore, id: &str) -> Option<ResourcePack> {
    if !BUILTIN_IDS.contains(&id) {
        return None;
    }
    let bytes = store
        .read(&format!("minecraft/resourcepacks/{id}.zip"))
        .ok()?;
    ResourcePack::from_zip(id.to_string(), bytes).ok()
}

/// The enabled packs, bottom to top: folder packs and the game's own optional packs. A pack
/// that cannot be opened is skipped.
pub fn local_stack(dir: &MinecraftDir, options: &GameOptions) -> Vec<ResourcePack> {
    let folder = dir.resource_pack_dir();
    let mut store = None;
    options
        .resource_packs
        .iter()
        .rev()
        .filter_map(|entry| entry_name(entry))
        .filter_map(|name| {
            if BUILTIN_IDS.contains(&name) && !folder.join(name).exists() {
                let store = store.get_or_insert_with(|| {
                    dir.asset_index_for_version(GAME_VERSION)
                        .ok()
                        .and_then(|index| dir.asset_store(&index).ok())
                });
                return store.as_ref().and_then(|store| builtin_pack(store, name));
            }
            match ResourcePack::open_local(&folder.join(name)) {
                Ok(pack) => Some(pack),
                Err(error) => {
                    log::warn!("resource pack {name} is not used: {error}");
                    None
                }
            }
        })
        .collect()
}

/// Everything the game reads through: the enabled local packs, then the server's.
pub fn full_stack(dir: &MinecraftDir, options: &GameOptions) -> Vec<ResourcePack> {
    let mut stack = local_stack(dir, options);
    stack.extend(server_packs::active());
    stack
}

/// The stack for the saved options, for code that starts before the game has its options.
pub fn current_stack() -> Vec<ResourcePack> {
    let Ok(dir) = MinecraftDir::locate() else {
        return server_packs::active();
    };
    let options = crate::safe_mode::modern_options(crate::wheel::options_path());
    full_stack(&dir, &options)
}

/// Shows the `resourcepacks` folder in the system file manager.
pub fn open_folder(path: &std::path::Path) {
    if std::fs::create_dir_all(path).is_err() {
        return;
    }
    let executable = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let spawned = std::process::Command::new(executable)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = spawned {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// What the loaded assets were built from, to tell when they are out of date.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stamp {
    local: Vec<String>,
    server: u64,
    /// Force Unicode Font and Japanese Glyph Variants, which choose among the letters.
    pub font: FilterOptions,
}

impl Stamp {
    pub fn now(options: &GameOptions) -> Self {
        Self {
            local: options
                .resource_packs
                .iter()
                .filter_map(|entry| entry_name(entry).map(str::to_owned))
                .collect(),
            server: server_packs::generation(),
            font: FilterOptions {
                uniform: options.force_unicode_font,
                jp: options.modern.on(Setting::JapaneseGlyphVariants),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_entries_name_folder_entries_only() {
        assert_eq!(entry_name("file/My Pack.zip"), Some("My Pack.zip"));
        assert_eq!(entry_name("file/folder pack"), Some("folder pack"));
        assert_eq!(entry_name("Old Pack.zip"), Some("Old Pack.zip"));
        for bad in [
            "vanilla",
            "file/",
            "file/..",
            "file/../x.zip",
            "file/a/b.zip",
            "file/a\\b.zip",
            "/etc/x.zip",
        ] {
            assert_eq!(entry_name(bad), None, "{bad}");
        }
        assert_eq!(option_entry("a.zip"), "a.zip");
    }

    #[test]
    fn the_first_pack_of_the_saved_list_wins() {
        let root = tempfile::tempdir().unwrap();
        let dir = MinecraftDir::at(root.path());
        for name in ["Top", "Bottom"] {
            let lang = dir.resource_pack_dir().join(name).join("assets/x/lang");
            std::fs::create_dir_all(&lang).unwrap();
            std::fs::write(lang.join("en_us.json"), name).unwrap();
            let meta = r#"{"pack":{"min_format":75,"max_format":75,"description":""}}"#;
            std::fs::write(dir.resource_pack_dir().join(name).join("pack.mcmeta"), meta).unwrap();
        }
        let options = GameOptions::parse(r#"resourcePacks:["Top","Bottom"]"#);
        let store = AssetStore::from_index(br#"{"objects":{}}"#, root.path().into())
            .unwrap()
            .with_packs(local_stack(&dir, &options));
        assert_eq!(store.read("x/lang/en_us.json").unwrap(), b"Top");
    }
}
