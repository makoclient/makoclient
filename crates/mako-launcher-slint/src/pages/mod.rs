mod consent;
mod import;
mod listing;
mod mods;
mod packs;
mod play;
mod quick_setup;
mod servers;
mod settings;

use std::sync::Arc;

use crate::appearance::Appearance;
use crate::launcher::Handle;
use crate::{AppWindow, Page};

const ALL: [(&str, Page); 5] = [
    (play::NAME, Page::Play),
    (mods::NAME, Page::Mods),
    (packs::NAME, Page::Packs),
    (servers::NAME, Page::Servers),
    (settings::NAME, Page::Settings),
];

pub use play::show as show_window;

/// Connects the pages that talk to the launcher state. Call once, on the main thread, before the event loop starts.
pub fn attach(app: &AppWindow, launcher: Handle, appearance: Arc<Appearance>) {
    consent::attach(app, &launcher);
    play::attach(app, launcher.clone());
    mods::attach(app, launcher.clone());
    packs::attach(app, launcher.clone());
    servers::attach(app, launcher.clone());
    import::attach(app, launcher.clone());
    quick_setup::attach(app, launcher.clone());
    settings::attach(app, launcher, appearance);
}

pub fn names() -> Vec<&'static str> {
    ALL.iter().map(|(name, _)| *name).collect()
}

pub fn init(app: &AppWindow) {
    play::init(app);
    servers::init(app);
    settings::init(app);
}

/// Puts a page into a fixed state for the screenshot mode.
pub fn fixture(app: &AppWindow, page: Page, state: &str) -> anyhow::Result<()> {
    // The update pill, its notices and the crash dialog are part of the window, not of a page.
    if let Some(result) = crate::updates::fixture(app, state) {
        return result;
    }
    match page {
        Page::Play if state == "consent" => {
            play::fixture(app, "signed-in")?;
            consent::fixture(app);
            Ok(())
        }
        Page::Play if state.starts_with("import-") => import::fixture(app, state),
        Page::Play if state.starts_with("themed-") => {
            play::fixture(app, "signed-in")?;
            crate::theme_particles::fixture(app, state)
        }
        Page::Play if state.starts_with("quick-") => quick_setup::fixture(app, state),
        Page::Play => play::fixture(app, state),
        Page::Mods => mods::fixture(app, state),
        Page::Packs => packs::fixture(app, state),
        Page::Servers => servers::fixture(app, state),
        Page::Settings => settings::fixture(app, state),
    }
}

/// The fixture a page shows in the screenshot mode when no `--state` is given.
pub fn default_state(page: Page) -> Option<&'static str> {
    match page {
        Page::Mods | Page::Packs => Some("list"),
        _ => None,
    }
}

pub fn by_name(name: &str) -> Option<Page> {
    ALL.iter()
        .find(|(page_name, _)| *page_name == name)
        .map(|(_, page)| *page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_finds_its_page() {
        for (name, page) in ALL {
            assert_eq!(by_name(name), Some(page));
        }
        assert_eq!(by_name("home"), None);
    }
}
