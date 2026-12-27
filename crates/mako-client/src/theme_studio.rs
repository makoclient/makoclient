//! "Edit theme": starts the launcher's Theme Studio as its own window (`mako-launcher-slint --theme-studio`), with the
//! theme the game shows when there is one. The studio saves into the launcher's themes; the game picks the
//! saved theme up by itself (`launcher_look`).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use mako_mods::active_theme::{self, Choice};

/// Whether players can open the studio: only in Dev builds, until it is ready.
pub const AVAILABLE: bool = cfg!(feature = "dev");

/// Set by the launcher when it starts the game (`mako_launcher_core::process::LAUNCHER_EXE_ENV`).
const LAUNCHER_EXE_ENV: &str = "MAKO_LAUNCHER_EXE";
/// Only the Slint launcher has the Theme Studio; the Tauri launcher would swallow `--theme-studio`.
const NAME: &str = "mako-launcher-slint";

fn slint_name() -> String {
    format!("{NAME}{}", std::env::consts::EXE_SUFFIX)
}

/// The Slint launcher program: next to the program that started the game, else next to the game.
fn launcher_exe(from_env: Option<PathBuf>, game: Option<&Path>) -> Option<PathBuf> {
    let name = slint_name();
    if let Some(path) = from_env.filter(|path| path.is_file()) {
        if path.file_name().is_some_and(|n| *n == *name) {
            return Some(path);
        }
        if let Some(found) = path
            .parent()
            .map(|dir| dir.join(&name))
            .filter(|p| p.is_file())
        {
            return Some(found);
        }
    }
    let found = game?.parent()?.join(&name);
    found.is_file().then_some(found)
}

/// The studio window this game started, while it is open.
static STUDIO: Mutex<Option<Child>> = Mutex::new(None);

/// Opens the studio on `applied` (the theme file applied in the game), else on the launcher's theme. The error
/// is the sentence the game shows.
pub fn open(applied: Option<PathBuf>) -> Result<(), String> {
    let mut studio = STUDIO.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(child) = studio.as_mut() {
        if matches!(child.try_wait(), Ok(None)) {
            return Err("The Theme Studio is already open.".to_string());
        }
        *studio = None;
    }
    let game = std::env::current_exe().ok();
    let exe = launcher_exe(
        std::env::var_os(LAUNCHER_EXE_ENV).map(PathBuf::from),
        game.as_deref(),
    )
    .ok_or("The Theme Studio needs the new Mako launcher, which was not found.")?;
    let mut command = Command::new(exe);
    command.arg("--theme-studio");
    if let Some(theme) = applied.filter(|path| path.is_file()).or_else(|| {
        active_theme::launcher_config_dir().and_then(|dir| Choice::read(&dir).path(&dir))
    }) {
        command.arg("--theme").arg(theme);
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "The Theme Studio could not be started.".to_string())?;
    // Kept so a second click does not open another window; `try_wait` above also collects the exit status.
    *studio = Some(child);
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_the_slint_launcher_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("mako-client");
        assert_eq!(launcher_exe(None, Some(&game)), None);
        let tauri = dir
            .path()
            .join(format!("mako-launcher{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&tauri, b"x").unwrap();
        assert_eq!(launcher_exe(Some(tauri.clone()), Some(&game)), None);
        let slint = dir.path().join(slint_name());
        std::fs::write(&slint, b"x").unwrap();
        assert_eq!(launcher_exe(None, Some(&game)), Some(slint.clone()));
        assert_eq!(launcher_exe(Some(tauri), None), Some(slint.clone()));
        assert_eq!(launcher_exe(Some(slint.clone()), None), Some(slint));
    }
}
