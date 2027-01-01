//! "Edit theme": starts the launcher's Theme Studio as its own window (`mako-launcher --theme-studio`), with the
//! theme the game shows when there is one. The studio saves into the launcher's themes; the game picks the
//! saved theme up by itself (`launcher_look`).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use mako_mods::active_theme::{self, Choice};

/// Set by a launcher that has the Theme Studio, to its own program, whatever its file is called
/// (`mako_launcher_core::process::STUDIO_EXE_ENV`).
const STUDIO_EXE_ENV: &str = "MAKO_THEME_STUDIO_EXE";
/// The Slint launcher as Cargo names it, for a game started without a launcher.
const NAME: &str = "mako-launcher-slint";

fn slint_name() -> String {
    format!("{NAME}{}", std::env::consts::EXE_SUFFIX)
}

/// The program that opens the studio: the one the launcher named, else a Slint launcher next to the game.
fn launcher_exe(from_env: Option<PathBuf>, game: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = from_env.filter(|path| path.is_file()) {
        return Some(path);
    }
    let found = game?.parent()?.join(slint_name());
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
        std::env::var_os(STUDIO_EXE_ENV).map(PathBuf::from),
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
    fn the_named_launcher_wins_under_any_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("mako-client");
        assert_eq!(launcher_exe(None, Some(&game)), None);
        let installed = dir
            .path()
            .join(format!("mako-launcher{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&installed, b"x").unwrap();
        assert_eq!(launcher_exe(None, Some(&game)), None);
        assert_eq!(
            launcher_exe(Some(installed.clone()), Some(&game)),
            Some(installed)
        );
        let slint = dir.path().join(slint_name());
        std::fs::write(&slint, b"x").unwrap();
        assert_eq!(launcher_exe(None, Some(&game)), Some(slint.clone()));
        assert_eq!(
            launcher_exe(Some(dir.path().join("gone")), Some(&game)),
            Some(slint)
        );
    }
}
