//! The Theme Studio as its own window: `mako-launcher --theme-studio [--theme <file>]` opens only the studio.
//! The launcher's Settings button and the game's "Edit theme" start it as a second process, so the studio can
//! stay open beside the game. Saving writes the theme and the choice; the launcher and the game pick both up
//! by themselves (`Appearance::watch`, the game's `launcher_look`).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result};
use slint::ComponentHandle;

use crate::ui::{Page, SettingsState};
use crate::{appearance, launcher, pages};

/// Whether players can open the studio: only in Dev builds, until it is ready.
pub const AVAILABLE: bool = mako_launcher_core::account::DEV_BUILD;

pub const FLAG: &str = "--theme-studio";
pub const THEME_FLAG: &str = "--theme";

/// How a launcher talks to a Theme Studio that is already open: it writes the theme's path (or nothing, to only
/// bring the window forward) into this file in the config folder, and the studio takes the file once it sees it.
const REQUEST_FILE: &str = "studio-request.txt";
const REQUEST_EVERY: Duration = Duration::from_millis(300);

/// The studio this launcher started, so a second click does not open a second window.
static OPENED: Mutex<Option<Child>> = Mutex::new(None);

/// Starts the studio window from the launcher. False when no process could be started; the caller then opens
/// the studio inside its own window.
pub fn open(theme: Option<&std::path::Path>) -> bool {
    let Ok(mut opened) = OPENED.lock() else {
        return false;
    };
    if let Some(child) = opened.as_mut()
        && matches!(child.try_wait(), Ok(None))
    {
        // Still open: it is asked to come forward and to load the theme, nothing new is started.
        return ask_open_studio(theme);
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut command = Command::new(exe);
    command.arg(FLAG);
    if let Some(theme) = theme {
        command.arg(THEME_FLAG).arg(theme);
    }
    match command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => {
            *opened = Some(child);
            true
        }
        Err(error) => {
            eprintln!("Cannot start the Theme Studio window: {error}");
            false
        }
    }
}

fn ask_open_studio(theme: Option<&Path>) -> bool {
    let Ok(folders) = launcher::Folders::for_user() else {
        return false;
    };
    write_request(&folders.config, theme).is_ok()
}

fn write_request(config: &Path, theme: Option<&Path>) -> std::io::Result<()> {
    let text = theme.map(|theme| theme.to_string_lossy().into_owned());
    let temp = config.join(format!(".{REQUEST_FILE}.tmp"));
    std::fs::create_dir_all(config)?;
    std::fs::write(&temp, text.unwrap_or_default())?;
    std::fs::rename(temp, config.join(REQUEST_FILE))
}

/// Takes the request a launcher left for this studio: `Some(None)` is "come forward", `Some(Some(path))` also
/// opens that theme. The file is removed, so a request is answered once.
fn take_request(config: &Path) -> Option<Option<PathBuf>> {
    let file = config.join(REQUEST_FILE);
    // Renamed first: a request written while this one is read lands in a fresh file, not in the one removed.
    static TAKEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let taken = config.join(format!(
        ".{REQUEST_FILE}.taken-{}-{}",
        std::process::id(),
        TAKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::rename(&file, &taken).ok()?;
    let text = std::fs::read_to_string(&taken);
    let _ = std::fs::remove_file(&taken);
    let text = text.ok()?;
    let path = PathBuf::from(text.trim());
    let theme = (!text.trim().is_empty() && path.extension().is_some_and(|ext| ext == "makotheme"))
        .then_some(path)
        .filter(|path| path.is_file());
    Some(theme)
}

/// Brings the window forward, as far as the desktop allows it (Wayland may only mark it as wanting attention).
fn raise(app: &crate::ui::AppWindow) {
    use slint::winit_030::WinitWindowAccessor;
    let window = app.window();
    window.set_minimized(false);
    let _ = window.with_winit_window(|window| window.focus_window());
}

/// Looks once in a while for a request from a launcher (own thread: only a file is read).
fn watch_requests(
    config: PathBuf,
    studio: pages::Studio,
    window: slint::Weak<crate::ui::AppWindow>,
) {
    let _ = std::thread::Builder::new()
        .name("studio-requests".into())
        .spawn(move || {
            loop {
                std::thread::sleep(REQUEST_EVERY);
                let Some(theme) = take_request(&config) else {
                    continue;
                };
                if let Some(theme) = theme {
                    studio.load(theme);
                }
                if window.upgrade_in_event_loop(|app| raise(&app)).is_err() {
                    return;
                }
            }
        });
}

/// `--theme-studio` and its `--theme <file>`: `None` when the studio is not asked for.
pub fn parse(args: &[String]) -> Result<Option<Option<PathBuf>>> {
    if !args.iter().any(|arg| arg == FLAG) {
        return Ok(None);
    }
    let mut theme = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            FLAG => {}
            THEME_FLAG => {
                theme = Some(PathBuf::from(
                    rest.next().context("--theme needs a .makotheme file")?,
                ));
            }
            other => anyhow::bail!("unknown argument {other} for {FLAG}"),
        }
    }
    Ok(Some(theme))
}

/// Runs the studio window until it is closed. It does not take the launcher's single-instance lock, checks no
/// updates and restores no accounts: it only edits themes and saves the choice.
pub fn run(theme: Option<PathBuf>) -> Result<()> {
    let app = crate::new_app()?;
    app.set_studio_only(true);
    app.set_page(Page::Settings);
    let folders = launcher::Folders::for_user()?;
    let state: launcher::Handle =
        std::sync::Arc::new(Mutex::new(launcher::Launcher::for_studio()?));
    let preferences = launcher::lock(&state)
        .and_then(|mut launcher| launcher.snapshot())
        .map(|snapshot| snapshot.preferences)
        .unwrap_or_default();
    let look = appearance::attach(&app, &folders.config, &preferences);
    let studio = pages::attach_studio(&app, state, look);
    // A request left by an earlier launcher click must not open a theme the player no longer asked for.
    let _ = std::fs::remove_file(folders.config.join(REQUEST_FILE));
    pages::studio_demo(&app);
    let settings = app.global::<SettingsState>();
    settings.set_studio_open(true);
    match theme {
        Some(path) => studio.load(path),
        None => settings.invoke_studio_opened(),
    }
    watch_requests(folders.config.clone(), studio.clone(), app.as_weak());
    app.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    app.show().context("show the Theme Studio window")?;
    slint::run_event_loop_until_quit().context("run the Theme Studio window")?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn the_studio_is_offered_only_in_a_dev_build() {
        assert_eq!(AVAILABLE, cfg!(feature = "dev"));
    }

    #[test]
    fn a_request_is_answered_once_and_only_for_a_theme_file() {
        let dir = std::env::temp_dir().join(format!("mako-studio-request-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(take_request(&dir), None);
        write_request(&dir, None).unwrap();
        assert_eq!(take_request(&dir), Some(None));
        assert_eq!(take_request(&dir), None);
        let theme = dir.join("a.makotheme");
        std::fs::write(&theme, b"x").unwrap();
        write_request(&dir, Some(&theme)).unwrap();
        assert_eq!(take_request(&dir), Some(Some(theme)));
        let other = dir.join("a.txt");
        std::fs::write(&other, b"x").unwrap();
        write_request(&dir, Some(&other)).unwrap();
        assert_eq!(take_request(&dir), Some(None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_studio_flags_are_read() {
        assert!(parse(&args(&[])).unwrap().is_none());
        assert_eq!(parse(&args(&["--theme-studio"])).unwrap(), Some(None));
        assert_eq!(
            parse(&args(&["--theme-studio", "--theme", "/t/a.makotheme"])).unwrap(),
            Some(Some(PathBuf::from("/t/a.makotheme")))
        );
        assert!(parse(&args(&["--theme-studio", "--theme"])).is_err());
        assert!(parse(&args(&["--theme-studio", "--page", "mods"])).is_err());
    }
}
