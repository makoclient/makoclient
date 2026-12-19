//! The first-start question about usage statistics, as in the web launcher: it opens while `analytics` is still
//! unanswered, and the import offer and Quick setup wait until the player answers it.

use std::sync::{Condvar, Mutex};

use slint::ComponentHandle;

use crate::launcher::{self, Handle};
use crate::ui::{AppWindow, ConsentState, SettingsState};

static ANSWERED: Mutex<bool> = Mutex::new(false);
static WAKE: Condvar = Condvar::new();

fn release() {
    let mut answered = ANSWERED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *answered = true;
    WAKE.notify_all();
}

/// Blocks a worker thread until the question is answered or was never needed.
pub fn wait() {
    let mut answered = ANSWERED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    while !*answered {
        answered = WAKE
            .wait(answered)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

/// Opens the question when it was never answered. Call once, on the main thread, before the event loop starts.
pub fn attach(app: &AppWindow, launcher: &Handle) {
    // A launcher whose preferences cannot be read does not ask: the first run goes on without the question.
    let unanswered = launcher::lock(launcher)
        .and_then(|mut launcher| launcher.snapshot())
        .is_ok_and(|snapshot| snapshot.preferences.analytics_unanswered());
    let state = app.global::<ConsentState>();
    state.on_answer({
        let window = app.as_weak();
        move |share| {
            if let Some(app) = window.upgrade() {
                app.global::<ConsentState>().set_open(false);
                // Saved like the switch in Settings -> Privacy, so that page shows the answer too.
                app.global::<SettingsState>()
                    .invoke_analytics_toggled(share);
            }
            release();
        }
    });
    if unanswered {
        state.set_open(true);
    } else {
        release();
    }
}

pub fn fixture(app: &AppWindow) {
    app.global::<ConsentState>().set_open(true);
}
