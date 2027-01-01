use crate::new_app;
use crate::ui::Page;
use anyhow::{Context, Result, anyhow};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel, SharedString};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

/// A key the screenshot mode can press before it takes the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Return,
    Space,
    Escape,
}

impl Press {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "tab" => Self::Tab,
            "shift-tab" => Self::BackTab,
            "up" => Self::Up,
            "down" => Self::Down,
            "left" => Self::Left,
            "right" => Self::Right,
            "return" | "enter" => Self::Return,
            "space" => Self::Space,
            "escape" | "esc" => Self::Escape,
            _ => return None,
        })
    }

    fn text(self) -> SharedString {
        match self {
            Self::Tab => Key::Tab.into(),
            Self::BackTab => Key::Backtab.into(),
            Self::Up => Key::UpArrow.into(),
            Self::Down => Key::DownArrow.into(),
            Self::Left => Key::LeftArrow.into(),
            Self::Right => Key::RightArrow.into(),
            Self::Return => Key::Return.into(),
            Self::Space => " ".into(),
            Self::Escape => Key::Escape.into(),
        }
    }
}

/// A pointer step the screenshot mode takes after the keys: move to a place, or click there, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    Move(f32, f32),
    Click(f32, f32),
    /// Press and release on their own, to stop in the middle of a drag.
    Press(f32, f32),
    Release(f32, f32),
    /// Lets the animations run for that many milliseconds, at most ten seconds.
    Wait(u64),
}

impl Pointer {
    /// `move:X:Y`, `click:X:Y` or `wait:MS`.
    pub fn from_name(name: &str) -> Option<Self> {
        if let Some(time) = name.strip_prefix("wait:") {
            return time.parse().ok().filter(|ms| *ms <= 10_000).map(Self::Wait);
        }
        let mut parts = name.split(':');
        let kind = parts.next()?;
        let x: f32 = parts.next()?.parse().ok()?;
        let y: f32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        match kind {
            "move" => Some(Self::Move(x, y)),
            "click" => Some(Self::Click(x, y)),
            "press" => Some(Self::Press(x, y)),
            "release" => Some(Self::Release(x, y)),
            _ => None,
        }
    }

    fn send(self, window: &MinimalSoftwareWindow) {
        use slint::LogicalPosition;
        use slint::platform::PointerEventButton;
        let (x, y) = match self {
            Self::Move(x, y) | Self::Click(x, y) | Self::Press(x, y) | Self::Release(x, y) => {
                (x, y)
            }
            Self::Wait(ms) => {
                let end = Instant::now() + Duration::from_millis(ms);
                while Instant::now() < end {
                    slint::platform::update_timers_and_animations();
                    std::thread::sleep(Duration::from_millis(5));
                }
                return;
            }
        };
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerMoved { position });
        match self {
            Self::Click(..) => {
                window.dispatch_event(WindowEvent::PointerPressed { position, button });
                window.dispatch_event(WindowEvent::PointerReleased { position, button });
            }
            Self::Press(..) => {
                window.dispatch_event(WindowEvent::PointerPressed { position, button })
            }
            Self::Release(..) => {
                window.dispatch_event(WindowEvent::PointerReleased { position, button })
            }
            Self::Move(..) | Self::Wait(..) => {}
        }
    }
}

/// Draws the page at `width` x `height` logical pixels and saves it. `scale` is the display scale, so the picture is
/// `width * scale` by `height * scale` pixels, as on a desktop set to that scale.
pub fn run(args: &crate::ScreenshotArgs) -> Result<()> {
    let crate::ScreenshotArgs {
        out,
        page,
        state,
        width,
        height,
        scale,
        light,
        game,
        background,
        keys,
        pointer,
    } = args;
    let (out, page, state, scale, background) = (
        out.as_path(),
        *page,
        state.as_deref(),
        *scale,
        background.as_deref(),
    );
    let physical = |logical: u32| {
        let pixels = (f64::from(logical) * f64::from(scale)).round();
        // In range: the size is at most 8192 and the scale at most 4.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let pixels = pixels as u32;
        pixels.max(1)
    };
    let (width, height) = (physical(*width), physical(*height));
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless {
        window: window.clone(),
    }))
    .map_err(|error| anyhow!("set the headless platform: {error}"))?;

    let app = new_app()?;
    app.set_page(page);
    crate::pages::show_env_badge(&app);
    if let Some(game) = game {
        crate::pages::fixture(&app, Page::Play, game)?;
    }
    if let Some(state) = state.or_else(|| crate::pages::default_state(page)) {
        crate::pages::fixture(&app, page, state)?;
    }
    if *light {
        crate::pages::light_fixture(&app);
    }
    if let Some(path) = background {
        crate::pages::show_picture(&app, path)?;
    }
    // The developer theme override also shows its colours and pictures here, to check a theme's art and figures.
    if let Some(loaded) = std::env::var_os("MAKO_LAUNCHER_THEME").and_then(|path| {
        crate::theme_art::load(path.as_ref(), &crate::theme_art::PictureCache::default())
    }) {
        loaded.look.apply(&app);
        crate::theme_art::apply(&app, loaded);
    }
    // `MAKO_CONFIG_DIR`: what "Match game theme" shows for the game settings there.
    if let Some(game) =
        std::env::var_os("MAKO_CONFIG_DIR").and_then(|dir| mako_mods::GameTheme::read(dir.as_ref()))
    {
        let cache = crate::theme_art::PictureCache::default();
        let loaded = crate::appearance::compose(None, None, Some(game), &cache);
        loaded.look.apply(&app);
        crate::theme_art::apply(&app, loaded);
    }
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    app.show().context("show the headless window")?;
    window.set_size(PhysicalSize::new(width, height));
    slint::platform::update_timers_and_animations();
    // `--tab N` and `--keys` press keys, to show the keyboard focus. Timers run after each key, as the focus trap
    // moves the focus from a timer.
    for key in keys {
        let text = key.text();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        slint::platform::update_timers_and_animations();
        slint::platform::update_timers_and_animations();
    }
    for step in pointer {
        step.send(&window);
        slint::platform::update_timers_and_animations();
        slint::platform::update_timers_and_animations();
    }
    slint::platform::update_timers_and_animations();
    // The Theme Studio's compare takes its Before picture once the window has its size.
    if state.is_some_and(|state| state.ends_with("-compare")) {
        crate::studio_compare::capture_for_screenshot(&app);
    }

    let mut pixels = vec![Rgb8Pixel::default(); width as usize * height as usize];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    app.hide().context("hide the headless window")?;

    write_png(out, width, height, &pixels).with_context(|| format!("write {}", out.display()))
}

fn write_png(out: &Path, width: u32, height: u32, pixels: &[Rgb8Pixel]) -> Result<()> {
    if let Some(dir) = out.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let bytes: Vec<u8> = pixels
        .iter()
        .flat_map(|pixel| [pixel.r, pixel.g, pixel.b])
        .collect();
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(out)?), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&bytes)?;
    writer.finish()?;
    Ok(())
}
