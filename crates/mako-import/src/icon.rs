use std::path::{Path, PathBuf};

use crate::pe_icon::{MAX_ICON_BYTES, icon_from_exe, valid_png};
use crate::report::Client;

const LINUX_SIZES: [&str; 6] = ["256x256", "192x192", "128x128", "96x96", "64x64", "48x48"];
const MAX_SCANNED: usize = 256;
const STORE_ICON_FILES: [&str; 4] = [
    "SmallLogo.altform-unplated_targetsize-256.png",
    "SmallLogo.scale-400.png",
    "StoreLogo.png",
    "SmallLogo.png",
];

fn xbox_games_dir(system_drive: &std::ffi::OsStr) -> PathBuf {
    let text = system_drive.to_string_lossy();
    let root = text.trim_end_matches(['\\', '/']);
    PathBuf::from(format!("{root}\\XboxGames"))
}

#[derive(Debug, Clone, Default)]
pub struct IconSearch {
    pub program_dirs: Vec<PathBuf>,
    pub desktop_dirs: Vec<PathBuf>,
    pub icon_dirs: Vec<PathBuf>,
}

impl IconSearch {
    pub fn from_process() -> Self {
        let var = |key: &str| {
            std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let mut search = Self::default();
        if cfg!(windows) {
            if let Some(local) = var("LOCALAPPDATA") {
                search.program_dirs.push(local.join("Programs"));
                search.program_dirs.push(local);
            }
            search.program_dirs.extend(var("ProgramFiles"));
            search.program_dirs.extend(var("ProgramFiles(x86)"));
            if let Some(drive) = var("SystemDrive") {
                search.program_dirs.push(xbox_games_dir(drive.as_os_str()));
            }
        } else {
            let share = var("XDG_DATA_HOME")
                .or_else(|| var("HOME").map(|home| home.join(".local").join("share")));
            let flatpak_user = var("HOME").map(|home| {
                home.join(".local")
                    .join("share")
                    .join("flatpak")
                    .join("exports")
                    .join("share")
            });
            let flatpak_system = PathBuf::from("/var/lib/flatpak/exports/share");
            let system = PathBuf::from("/usr/share");
            for base in share
                .into_iter()
                .chain(flatpak_user)
                .chain([flatpak_system, system])
            {
                search.desktop_dirs.push(base.join("applications"));
                search.icon_dirs.push(base.join("icons"));
            }
            search.icon_dirs.push(PathBuf::from("/usr/share/pixmaps"));
            search
                .icon_dirs
                .extend(var("HOME").map(|home| home.join(".icons")));
        }
        search
    }
}

fn keyword(client: Client) -> Option<&'static str> {
    match client {
        Client::Lunar => Some("lunar"),
        Client::Dawn => Some("dawn"),
        Client::Feather => Some("feather"),
        Client::Badlion => Some("badlion"),
        Client::Labymod => Some("labymod"),
        Client::Vanilla => Some("minecraft"),
    }
}

fn lower_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn read_dir_sorted(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .take(MAX_SCANNED)
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    paths
}

fn windows_dir_icon(word: &str, dir: &Path) -> Option<Vec<u8>> {
    for file in read_dir_sorted(dir) {
        let name = lower_name(&file);
        if name.ends_with(".exe")
            && name.contains(word)
            && !name.contains("uninstall")
            && let Some(png) = icon_from_exe(&file)
        {
            return Some(png);
        }
    }
    STORE_ICON_FILES
        .iter()
        .find_map(|name| read_png(&dir.join(name)))
}

fn windows_icon(word: &str, search: &IconSearch) -> Option<Vec<u8>> {
    for program in &search.program_dirs {
        for folder in read_dir_sorted(program) {
            if !folder.is_dir() || !lower_name(&folder).contains(word) {
                continue;
            }
            if let Some(png) = windows_dir_icon(word, &folder) {
                return Some(png);
            }
            let content = folder.join("Content");
            if content.is_dir()
                && let Some(png) = windows_dir_icon(word, &content)
            {
                return Some(png);
            }
        }
    }
    None
}

fn desktop_icon_name(text: &str) -> Option<String> {
    let mut in_entry = false;
    for line in text.lines().take(200) {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some(value) = line.strip_prefix("Icon=") {
            let value = value.trim();
            return (!value.is_empty()).then(|| value.to_string());
        }
    }
    None
}

fn read_png(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ICON_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    valid_png(&bytes).then_some(bytes)
}

fn themed_icon(name: &str, search: &IconSearch) -> Option<Vec<u8>> {
    if name.contains(['/', '\\']) || name.contains("..") {
        let path = Path::new(name);
        let is_png = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
        return if path.is_absolute() && is_png {
            read_png(path)
        } else {
            None
        };
    }
    for size in LINUX_SIZES {
        for dir in &search.icon_dirs {
            let themed = dir
                .join("hicolor")
                .join(size)
                .join("apps")
                .join(format!("{name}.png"));
            if let Some(png) = read_png(&themed) {
                return Some(png);
            }
        }
    }
    search
        .icon_dirs
        .iter()
        .find_map(|dir| read_png(&dir.join(format!("{name}.png"))))
}

fn linux_icon(word: &str, search: &IconSearch) -> Option<Vec<u8>> {
    for dir in &search.desktop_dirs {
        for file in read_dir_sorted(dir) {
            let name = lower_name(&file);
            if !name.ends_with(".desktop") || !name.contains(word) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            if text.len() > 64 * 1024 {
                continue;
            }
            if let Some(png) = desktop_icon_name(&text).and_then(|icon| themed_icon(&icon, search))
            {
                return Some(png);
            }
        }
    }
    None
}

pub fn client_icon(client: Client, search: &IconSearch) -> Option<Vec<u8>> {
    let word = keyword(client)?;
    windows_icon(word, search).or_else(|| linux_icon(word, search))
}

pub fn cached_client_icon(
    client: Client,
    search: &IconSearch,
    cache_dir: Option<&Path>,
) -> Option<Vec<u8>> {
    let cached = cache_dir.map(|dir| dir.join(format!("{}.png", client.id())));
    if let Some(png) = cached.as_deref().and_then(read_png) {
        return Some(png);
    }
    let png = client_icon(client, search)?;
    if let Some(path) = cached
        && let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_ok()
    {
        let _ = std::fs::write(path, &png);
    }
    Some(png)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::pe_icon::tests::{dib_2x2, encode_png, exe_with_icon};
    use crate::testutil::TempDir;

    fn lunar_install(root: &TempDir) -> IconSearch {
        let dir = root.0.join("Programs").join("lunarclient");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Lunar Client.exe"), exe_with_icon(&dib_2x2(), 2)).unwrap();
        std::fs::write(dir.join("Uninstall Lunar Client.exe"), b"junk").unwrap();
        IconSearch {
            program_dirs: vec![root.0.join("Programs")],
            ..IconSearch::default()
        }
    }

    #[test]
    fn finds_the_windows_icon_in_an_installed_exe() {
        let root = TempDir::new();
        let search = lunar_install(&root);
        let png = client_icon(Client::Lunar, &search).unwrap();
        assert!(valid_png(&png));
        assert!(client_icon(Client::Dawn, &search).is_none());
    }

    #[test]
    fn finds_the_minecraft_launcher_icon_from_its_install() {
        let root = TempDir::new();
        let dir = root.0.join("Programs").join("Minecraft Launcher");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("MinecraftLauncher.exe"),
            exe_with_icon(&dib_2x2(), 2),
        )
        .unwrap();
        let search = IconSearch {
            program_dirs: vec![root.0.join("Programs")],
            ..IconSearch::default()
        };
        assert!(valid_png(&client_icon(Client::Vanilla, &search).unwrap()));
    }

    #[test]
    fn finds_the_minecraft_launcher_icon_inside_xbox_games_content() {
        let root = TempDir::new();
        let content = root
            .0
            .join("XboxGames")
            .join("Minecraft Launcher")
            .join("Content");
        std::fs::create_dir_all(&content).unwrap();
        std::fs::write(content.join("Minecraft.exe"), exe_with_icon(&dib_2x2(), 2)).unwrap();
        let search = IconSearch {
            program_dirs: vec![root.0.join("XboxGames")],
            ..IconSearch::default()
        };
        assert!(valid_png(&client_icon(Client::Vanilla, &search).unwrap()));
    }

    #[test]
    fn falls_back_to_store_png_inside_xbox_games_content() {
        let root = TempDir::new();
        let content = root
            .0
            .join("XboxGames")
            .join("Minecraft Launcher")
            .join("Content");
        std::fs::create_dir_all(&content).unwrap();
        let png = encode_png(16, 16, &[9; 1024]);
        std::fs::write(
            content.join("SmallLogo.altform-unplated_targetsize-256.png"),
            &png,
        )
        .unwrap();
        let search = IconSearch {
            program_dirs: vec![root.0.join("XboxGames")],
            ..IconSearch::default()
        };
        assert_eq!(client_icon(Client::Vanilla, &search).unwrap(), png);
    }

    #[test]
    fn xbox_games_dir_handles_drive_without_trailing_slash() {
        assert_eq!(
            xbox_games_dir(std::ffi::OsStr::new("C:")),
            Path::new(r"C:\XboxGames")
        );
        assert_eq!(
            xbox_games_dir(std::ffi::OsStr::new(r"D:\")),
            Path::new(r"D:\XboxGames")
        );
    }

    #[test]
    fn finds_the_linux_icon_from_the_desktop_file() {
        let root = TempDir::new();
        let png = encode_png(8, 8, &[7; 256]);
        let themed = root.0.join("icons/hicolor/128x128/apps");
        std::fs::create_dir_all(&themed).unwrap();
        std::fs::write(themed.join("dawn-client.png"), &png).unwrap();
        root.write(
            "applications/dawn.desktop",
            "[Desktop Entry]\nName=Dawn\nIcon=dawn-client\n",
        );
        let search = IconSearch {
            desktop_dirs: vec![root.0.join("applications")],
            icon_dirs: vec![root.0.join("icons")],
            ..IconSearch::default()
        };
        assert_eq!(client_icon(Client::Dawn, &search).unwrap(), png);
    }

    #[test]
    fn linux_icon_paths_must_be_absolute_png_files() {
        let root = TempDir::new();
        let png = encode_png(4, 4, &[1; 64]);
        std::fs::write(root.0.join("logo.png"), &png).unwrap();
        let search = IconSearch::default();
        let absolute = root.0.join("logo.png");
        assert_eq!(
            themed_icon(absolute.to_str().unwrap(), &search).unwrap(),
            png
        );
        assert!(themed_icon("../logo.png", &search).is_none());
        assert!(themed_icon("logo.txt", &search).is_none());
    }

    #[test]
    fn oversize_or_broken_png_is_ignored() {
        let root = TempDir::new();
        std::fs::write(root.0.join("bad.png"), b"not a png").unwrap();
        let big = encode_png(300, 300, &vec![0; 300 * 300 * 4]);
        std::fs::write(root.0.join("big.png"), big).unwrap();
        assert!(read_png(&root.0.join("bad.png")).is_none());
        assert!(read_png(&root.0.join("big.png")).is_none());
    }

    #[test]
    fn the_icon_is_cached_and_survives_removal_of_the_install() {
        let root = TempDir::new();
        let search = lunar_install(&root);
        let cache = root.0.join("cache");
        let first = cached_client_icon(Client::Lunar, &search, Some(&cache)).unwrap();
        assert!(cache.join("lunar.png").is_file());
        let again = cached_client_icon(Client::Lunar, &IconSearch::default(), Some(&cache));
        assert_eq!(again.unwrap(), first);
    }

    #[test]
    fn a_missing_install_gives_no_icon_and_no_error() {
        let search = IconSearch::default();
        assert!(cached_client_icon(Client::Dawn, &search, None).is_none());
    }
}
