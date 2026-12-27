#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod appearance;
mod contrast;
mod file_pick;
mod focus;
mod launcher;
mod pages;
mod picture_clean;
mod release_notes;
mod rows;
mod screenshot;
mod snap;
mod studio_compare;
mod studio_window;
mod theme_art;
mod theme_check;
mod theme_particles;
mod theme_parts;
mod ui_sound;
mod updates;
mod window_drag;

use anyhow::{Context, Result, bail};
use mako_launcher_core::single_instance::{self, Message, Outcome};
use slint::ComponentHandle;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}

use ui::{AppWindow, Page};

const VERSION: &str = env!("MAKO_LAUNCHER_VERSION");

struct ScreenshotArgs {
    out: PathBuf,
    page: Page,
    state: Option<String>,
    /// The window size in logical pixels; the picture is this times `scale`.
    width: u32,
    height: u32,
    /// The display scale (`--scale 1.5`), as a desktop set to 150 %.
    scale: f32,
    /// A picture shown as a theme's background (`--background sky.png`).
    background: Option<String>,
    /// Keys pressed before the picture is taken (`--tab N`, `--keys tab,down,return`).
    keys: Vec<screenshot::Press>,
    /// Pointer moves and clicks after the keys (`--pointer move:600:300,click:600:300`); `press` and `release` stop in the middle of a drag.
    pointer: Vec<screenshot::Pointer>,
}

fn main() -> Result<()> {
    // The delta update helper runs before anything else, as in the Tauri launcher.
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(helper) = mako_launcher_core::delta::Helper::from_args(&args) {
        if let Err(error) = helper.run() {
            eprintln!("The delta update helper failed: {error}");
        }
        return Ok(());
    }
    let list: Vec<String> = std::env::args().skip(1).collect();
    if let Some(theme) = studio_window::parse(&list)? {
        if !studio_window::AVAILABLE {
            bail!("the Theme Studio is not available in this build");
        }
        return studio_window::run(theme);
    }
    match parse_args(list.into_iter())? {
        Some(args) => screenshot::run(&args),
        None => run_window(),
    }
}

fn run_window() -> Result<()> {
    let app = new_app()?;
    // A second launcher asks the first one to show its window, also when it is hidden for the game.
    let shower = app.as_weak();
    let primary = match single_instance::acquire(move |Message::Show| {
        let _ = shower.upgrade_in_event_loop(|app| pages::show_window(&app));
    })
    .context("check for a running launcher")?
    {
        Outcome::First(primary) => primary,
        Outcome::Second => return Ok(()),
    };
    let folders = launcher::Folders::for_user()?;
    let boot = updates::boot(&folders.config)?;
    match boot.start {
        updates::Start::Run => {}
        updates::Start::Exit => return Ok(()),
        updates::Start::Restart => {
            drop(primary);
            return updates::restart();
        }
    }
    let launcher: launcher::Handle = Arc::new(Mutex::new(launcher::Launcher::open(boot)?));
    // A launcher whose preferences cannot be read yet still opens, with the default look.
    let preferences = launcher::lock(&launcher)
        .and_then(|mut launcher| launcher.snapshot())
        .map(|snapshot| snapshot.preferences)
        .unwrap_or_default();
    let appearance = appearance::attach(&app, &folders.config, &preferences);
    pages::attach(&app, launcher.clone(), appearance);
    release_notes::attach(&app, &folders.config, VERSION);
    updates::attach(&app, launcher.clone());
    // The window closes for good only when no game runs: the game's account requests go through this process.
    app.window().on_close_requested(move || {
        let running = launcher::lock(&launcher).is_ok_and(|mut launcher| launcher.running());
        if !running {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    });
    app.show().context("show the launcher window")?;
    slint::run_event_loop_until_quit().context("run the launcher window")?;
    drop(primary);
    // An installed update starts the new launcher now that this one no longer holds the single-instance name.
    updates::after_loop()
}

fn new_app() -> Result<AppWindow> {
    let app = AppWindow::new().context("create the launcher window")?;
    app.set_version(VERSION.into());
    if mako_launcher_core::account::DEV_BUILD {
        app.set_product_name("Mako Launcher Dev".into());
    }
    pages::init(&app);
    focus::init(&app);
    contrast::init(&app);
    window_drag::init(&app);
    snap::init(&app);
    Ok(app)
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Option<ScreenshotArgs>> {
    let mut out = None;
    let mut page = Page::Play;
    let mut state = None;
    let mut size = (1180, 780);
    let mut scale = 1.0;
    let mut background = None;
    let mut keys = Vec::new();
    let mut pointer = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--screenshot" => out = Some(PathBuf::from(value()?)),
            "--page" => {
                let name = value()?;
                page = pages::by_name(&name).with_context(|| {
                    format!(
                        "unknown page {name}, use one of {}",
                        pages::names().join(", ")
                    )
                })?;
            }
            "--state" => state = Some(value()?),
            "--size" => size = parse_size(&value()?)?,
            "--scale" => scale = parse_scale(&value()?)?,
            "--background" => background = Some(value()?),
            "--tab" => {
                let count: usize = value()?.parse().context("--tab needs a count")?;
                keys.extend(std::iter::repeat_n(screenshot::Press::Tab, count));
            }
            "--keys" => {
                for name in value()?.split(',') {
                    keys.push(
                        screenshot::Press::from_name(name)
                            .with_context(|| format!("unknown key {name}"))?,
                    );
                }
            }
            "--pointer" => {
                for step in value()?.split(',') {
                    pointer.push(screenshot::Pointer::from_name(step).with_context(|| {
                        format!(
                            "pointer step {step} is not move, click, press or release with :X:Y"
                        )
                    })?);
                }
            }
            _ => bail!("unknown argument {arg}"),
        }
    }
    Ok(out.map(|out| ScreenshotArgs {
        out,
        page,
        state,
        width: size.0,
        height: size.1,
        scale,
        background,
        keys,
        pointer,
    }))
}

fn parse_size(text: &str) -> Result<(u32, u32)> {
    let (width, height) = text
        .split_once('x')
        .with_context(|| format!("size {text} is not WIDTHxHEIGHT"))?;
    let width: u32 = width.parse().context("size width")?;
    let height: u32 = height.parse().context("size height")?;
    if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
        bail!("size {text} is out of range");
    }
    Ok((width, height))
}

fn parse_scale(text: &str) -> Result<f32> {
    let scale: f32 = text
        .parse()
        .with_context(|| format!("scale {text} is not a number"))?;
    if !(0.5..=4.0).contains(&scale) {
        bail!("scale {text} is out of range, use 0.5 to 4");
    }
    Ok(scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Option<ScreenshotArgs>> {
        parse_args(list.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn no_arguments_open_the_window() {
        assert!(matches!(args(&[]), Ok(None)));
    }

    #[test]
    fn screenshot_arguments() {
        let parsed = args(&[
            "--screenshot",
            "out.png",
            "--page",
            "mods",
            "--state",
            "running",
            "--size",
            "1280x800",
            "--scale",
            "1.5",
            "--tab",
            "2",
            "--keys",
            "down,shift-tab,return",
            "--pointer",
            "move:10:20,click:30.5:40",
        ]);
        let Ok(Some(parsed)) = parsed else {
            panic!("screenshot arguments were not parsed");
        };
        assert_eq!(parsed.out, PathBuf::from("out.png"));
        assert_eq!(parsed.page, Page::Mods);
        assert_eq!(parsed.state.as_deref(), Some("running"));
        assert_eq!((parsed.width, parsed.height), (1280, 800));
        assert!((parsed.scale - 1.5).abs() < f32::EPSILON);
        use screenshot::Press;
        assert_eq!(
            parsed.keys,
            [
                Press::Tab,
                Press::Tab,
                Press::Down,
                Press::BackTab,
                Press::Return
            ]
        );
        assert_eq!(
            parsed.pointer,
            [
                screenshot::Pointer::Move(10.0, 20.0),
                screenshot::Pointer::Click(30.5, 40.0)
            ]
        );
    }

    #[test]
    fn bad_arguments_fail() {
        assert!(args(&["--page", "nope"]).is_err());
        assert!(args(&["--size", "12x"]).is_err());
        assert!(args(&["--size", "0x10"]).is_err());
        assert!(args(&["--scale", "x"]).is_err());
        assert!(args(&["--scale", "9"]).is_err());
        assert!(args(&["--screenshot"]).is_err());
        assert!(args(&["--other"]).is_err());
        assert!(args(&["--tab", "x"]).is_err());
        assert!(args(&["--keys", "tab,jump"]).is_err());
        assert!(args(&["--pointer", "jump:1:2"]).is_err());
        assert!(args(&["--pointer", "move:1"]).is_err());
    }
}
