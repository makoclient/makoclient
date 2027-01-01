//! Moving the frameless window by its top bar. A left press on the empty bar starts the system's own window move
//! at once, as native title bars do, so Windows, macOS, X11 and Wayland all move the window smoothly. A second press
//! soon after on the same spot is a double click on a title bar.
//!
//! Windows does not go through winit's `drag_window`: winit 0.30 remembers a move until Windows reports its end, and
//! a mere click on the bar of a maximised window starts none, so every later move was ignored.

use std::cell::Cell;
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;

use crate::ui::{AppWindow, TitleBar};

/// Two presses closer than this count as a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(450);

/// What a press on the bar does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Move,
    ToggleMaximized,
}

/// Where the window was at a press, in pixels. A real drag moves the window and the system's move takes the
/// release, so a moved window means the first press was a drag, not half of a double click.
type Spot = (i32, i32);

/// The window may shift this many pixels between two presses of a double click.
const SAME_SPOT: i32 = 4;

/// The first press starts a move; a second within `DOUBLE_CLICK`, with the window still where the first press found
/// it, toggles maximised and starts no move.
fn classify(last: Option<(Instant, Spot)>, now: Instant, spot: Spot) -> Press {
    match last {
        Some((last, at))
            if now.saturating_duration_since(last) < DOUBLE_CLICK
                && (at.0 - spot.0).abs() <= SAME_SPOT
                && (at.1 - spot.1).abs() <= SAME_SPOT =>
        {
            Press::ToggleMaximized
        }
        _ => Press::Move,
    }
}

pub fn init(app: &AppWindow) {
    let window = app.as_weak();
    app.global::<TitleBar>().on_pressed(move || {
        if let Some(app) = window.upgrade() {
            app.invoke_title_bar_pressed();
        }
    });
    let window = app.as_weak();
    let last = Cell::new(None);
    app.on_title_bar_pressed(move || {
        let Some(app) = window.upgrade() else {
            return;
        };
        let now = Instant::now();
        let position = app.window().position();
        let spot = (position.x, position.y);
        match classify(last.get(), now, spot) {
            Press::ToggleMaximized => {
                last.set(None);
                double_click(app.window());
            }
            Press::Move => {
                last.set(Some((now, spot)));
                start_move(&app);
            }
        }
    });
}

/// Not a winit window (the headless screenshot mode): nothing to move.
fn start_move(app: &AppWindow) {
    app.window().with_winit_window(|window| {
        #[cfg(windows)]
        if let Some(handle) = crate::front::handle(window) {
            mako_sysmem::desktop::start_window_move(handle);
        }
        #[cfg(not(windows))]
        let _ = window.drag_window();
    });
    #[cfg(any(windows, target_os = "macos"))]
    release_pointer(app);
}

/// Maximises or restores the window, or does what the player chose for title bars in the settings of macOS.
fn double_click(window: &slint::Window) {
    #[cfg(target_os = "macos")]
    match crate::macos::title_bar_double_click().as_deref() {
        Some("Minimize") => return window.set_minimized(true),
        Some("None") => return,
        _ => {}
    }
    window.set_maximized(!window.is_maximized());
}

/// Windows and macOS keep the mouse release of a window move to themselves. Without one Slint would think the bar is
/// still pressed and send it the next clicks. The spot is outside the window, so nothing there is clicked.
#[cfg(any(windows, target_os = "macos"))]
fn release_pointer(app: &AppWindow) {
    let window = app.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(app) = window.upgrade() {
            app.window()
                .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                    position: slint::LogicalPosition::new(-1.0, -1.0),
                    button: slint::platform::PointerEventButton::Left,
                });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_second_press_toggles_and_a_slow_one_moves() {
        let start = Instant::now();
        assert_eq!(classify(None, start, (0, 0)), Press::Move);
        assert_eq!(
            classify(
                Some((start, (10, 10))),
                start + Duration::from_millis(200),
                (10, 10)
            ),
            Press::ToggleMaximized
        );
        assert_eq!(
            classify(
                Some((start, (10, 10))),
                start + Duration::from_secs(1),
                (10, 10)
            ),
            Press::Move
        );
    }

    #[test]
    fn a_press_after_a_real_drag_is_not_a_double_click() {
        let start = Instant::now();
        assert_eq!(
            classify(
                Some((start, (10, 10))),
                start + Duration::from_millis(200),
                (300, 120)
            ),
            Press::Move
        );
    }
}
