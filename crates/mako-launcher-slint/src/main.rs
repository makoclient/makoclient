mod pages;
mod screenshot;

use anyhow::{Context, Result, bail};
use slint::ComponentHandle;
use std::path::PathBuf;

#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}

use ui::{AppWindow, Page};

const VERSION: &str = env!("MAKO_LAUNCHER_VERSION");

struct ScreenshotArgs {
    out: PathBuf,
    page: Page,
    width: u32,
    height: u32,
}

fn main() -> Result<()> {
    match parse_args(std::env::args().skip(1))? {
        Some(args) => screenshot::run(&args.out, args.page, args.width, args.height),
        None => run_window(),
    }
}

fn run_window() -> Result<()> {
    let app = new_app()?;
    app.run().context("run the launcher window")
}

fn new_app() -> Result<AppWindow> {
    let app = AppWindow::new().context("create the launcher window")?;
    app.set_version(VERSION.into());
    pages::init(&app);
    Ok(app)
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Option<ScreenshotArgs>> {
    let mut out = None;
    let mut page = Page::Play;
    let mut size = (1180, 780);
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
            "--size" => size = parse_size(&value()?)?,
            _ => bail!("unknown argument {arg}"),
        }
    }
    Ok(out.map(|out| ScreenshotArgs {
        out,
        page,
        width: size.0,
        height: size.1,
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
            "--size",
            "1280x800",
        ]);
        let Ok(Some(parsed)) = parsed else {
            panic!("screenshot arguments were not parsed");
        };
        assert_eq!(parsed.out, PathBuf::from("out.png"));
        assert_eq!(parsed.page, Page::Mods);
        assert_eq!((parsed.width, parsed.height), (1280, 800));
    }

    #[test]
    fn bad_arguments_fail() {
        assert!(args(&["--page", "nope"]).is_err());
        assert!(args(&["--size", "12x"]).is_err());
        assert!(args(&["--size", "0x10"]).is_err());
        assert!(args(&["--screenshot"]).is_err());
        assert!(args(&["--other"]).is_err());
    }
}
