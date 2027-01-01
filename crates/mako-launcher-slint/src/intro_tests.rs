//! The start animation (`ui/intro.slint`), played with a made-up clock.

use crate::ui::{AppWindow, Intro, Page, PlayState};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Clipboard, Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, PhysicalSize, PlatformError, Rgb8Pixel, SharedString,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const WIDTH: u32 = 1024;
const HEIGHT: u32 = 640;

struct Stage {
    window: Rc<MinimalSoftwareWindow>,
    clock: Rc<Cell<Duration>>,
    clipboard: Rc<RefCell<Option<String>>>,
}

impl Platform for Stage {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }

    fn set_clipboard_text(&self, text: &str, _: Clipboard) {
        *self.clipboard.borrow_mut() = Some(text.to_owned());
    }
}

pub struct Show {
    pub app: AppWindow,
    window: Rc<MinimalSoftwareWindow>,
    clock: Rc<Cell<Duration>>,
    clipboard: Rc<RefCell<Option<String>>>,
}

impl Show {
    pub fn open(state: &str) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let clock = Rc::new(Cell::new(Duration::from_secs(1)));
        let clipboard = Rc::<RefCell<Option<String>>>::default();
        slint::platform::set_platform(Box::new(Stage {
            window: window.clone(),
            clock: clock.clone(),
            clipboard: clipboard.clone(),
        }))
        .expect("each test has its own thread");
        let app = crate::new_app().unwrap();
        app.set_page(Page::Play);
        crate::pages::fixture(&app, Page::Play, state).unwrap();
        // The drifting scene would make two pictures differ.
        app.global::<PlayState>().set_scene_awake(false);
        app.show().unwrap();
        let show = Self {
            app,
            window,
            clock,
            clipboard,
        };
        show.resize(WIDTH, HEIGHT);
        show
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.window.set_size(PhysicalSize::new(width, height));
        self.pass(0);
    }

    pub fn turn_to(&self, page: Page, state: &str) {
        self.app.set_page(page);
        crate::pages::fixture(&self.app, page, state).unwrap();
        self.app.global::<PlayState>().set_scene_awake(false);
        // Colours that fade have arrived.
        self.pass(1000);
    }

    pub fn press(&self, key: Key) {
        let text: SharedString = key.into();
        self.window
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.window
            .dispatch_event(WindowEvent::KeyReleased { text });
        self.pass(1000);
    }

    pub fn press_at(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        self.window
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        self.window
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        self.pass(1000);
    }

    pub fn activate(&self, active: bool) {
        self.window
            .dispatch_event(WindowEvent::WindowActiveChanged(active));
        self.pass(1000);
    }

    pub fn copied(&self) -> Option<String> {
        self.clipboard.borrow().clone()
    }

    /// Lets time pass in steps of a frame.
    pub fn pass(&self, milliseconds: u64) {
        for _ in 0..milliseconds / 16 {
            self.clock.set(self.clock.get() + Duration::from_millis(16));
            slint::platform::update_timers_and_animations();
        }
        slint::platform::update_timers_and_animations();
    }

    pub fn picture(&self) -> Vec<Rgb8Pixel> {
        let size = self.window.size();
        let mut pixels = vec![Rgb8Pixel::default(); (size.width * size.height) as usize];
        // Drawing makes the parts that only now exist, so the second picture is the settled one.
        for _ in 0..2 {
            self.window.request_redraw();
            self.window.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, size.width as usize);
            });
            self.pass(0);
        }
        pixels
    }

    fn intro(&self) -> Intro<'_> {
        self.app.global::<Intro>()
    }
}

/// How many pixels differ, as a failed test should not print both pictures.
pub fn different(one: &[Rgb8Pixel], other: &[Rgb8Pixel]) -> usize {
    one.iter().zip(other).filter(|(a, b)| a != b).count()
}

#[test]
fn the_start_animation_lets_the_launcher_be_used_within_0_4_seconds() {
    let show = Show::open("signed-in");
    show.intro().set_playing(true);
    show.picture();
    let mut took = 0;
    while !show.intro().get_open() {
        show.pass(16);
        took += 16;
        assert!(took <= 400, "still closed after {took} ms");
    }
    assert!(took >= 250, "open after {took} ms, before anyone saw it");
    while show.intro().get_playing() {
        show.pass(16);
        took += 16;
        assert!(took <= 600, "still playing after {took} ms");
    }
}

#[test]
fn its_last_moment_is_the_launcher() {
    for state in ["signed-in", "beta-locked", "light"] {
        std::thread::spawn(move || {
            let show = Show::open(state);
            let launcher = show.picture();
            show.intro().set_playing(true);
            show.intro().set_held(600.0);
            assert!(different(&launcher, &show.picture()) > 100_000, "{state}");
            show.intro().set_held(show.intro().get_length());
            assert_eq!(different(&launcher, &show.picture()), 0, "{state}");
            show.intro().set_playing(false);
            assert_eq!(different(&launcher, &show.picture()), 0, "{state}");
        })
        .join()
        .unwrap();
    }
}

#[test]
fn a_click_skips_it() {
    let show = Show::open("signed-in");
    show.intro().set_playing(true);
    show.picture();
    show.pass(200);
    show.picture();
    let position = LogicalPosition::new(300.0, 300.0);
    let button = PointerEventButton::Left;
    show.window
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    show.window
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    assert!(!show.intro().get_playing());
}
