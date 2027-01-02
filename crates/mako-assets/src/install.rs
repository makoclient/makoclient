use crate::MinecraftDir;

pub const GAME_VERSION: &str = "1.8.9";
pub const ASSET_INDEX: &str = "1.8";
pub const MISSING_FILES_EXIT_CODE: i32 = 78;
/// The game exits with this when no graphics API would start. It has told the player already.
pub const GRAPHICS_FAILED_EXIT_CODE: i32 = 79;
const PROBE_TEXTURE: &str = "assets/minecraft/textures/blocks/stone.png";

impl MinecraftDir {
    pub fn has_game_files(&self) -> bool {
        let jar_ok = self
            .version(GAME_VERSION)
            .and_then(|mut jar| jar.read(PROBE_TEXTURE))
            .is_ok();
        jar_ok
            && self
                .root()
                .join("assets")
                .join("indexes")
                .join(format!("{ASSET_INDEX}.json"))
                .is_file()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::{Path, PathBuf};

    use super::*;

    fn write_jar(path: &Path, entry: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mako-install-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn game_files_need_a_valid_jar_and_the_asset_index() {
        let root = scratch();
        let mc = MinecraftDir::at(&root);
        assert!(!mc.has_game_files());

        let jar = root.join("versions/1.8.9/1.8.9.jar");
        write_jar(&jar, PROBE_TEXTURE);
        assert!(!mc.has_game_files());

        let index = root.join("assets/indexes/1.8.json");
        std::fs::create_dir_all(index.parent().unwrap()).unwrap();
        std::fs::write(&index, b"{}").unwrap();
        assert!(mc.has_game_files());

        std::fs::write(&jar, b"not a zip").unwrap();
        assert!(!mc.has_game_files());

        write_jar(&jar, "other.txt");
        assert!(!mc.has_game_files());

        let _ = std::fs::remove_dir_all(&root);
    }
}
