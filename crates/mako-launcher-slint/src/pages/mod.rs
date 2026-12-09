mod mods;
mod packs;
mod play;
mod servers;
mod settings;

use crate::{AppWindow, Page};

const ALL: [(&str, Page); 5] = [
    (play::NAME, Page::Play),
    (mods::NAME, Page::Mods),
    (packs::NAME, Page::Packs),
    (servers::NAME, Page::Servers),
    (settings::NAME, Page::Settings),
];

pub fn names() -> Vec<&'static str> {
    ALL.iter().map(|(name, _)| *name).collect()
}

pub fn init(app: &AppWindow) {
    play::init(app);
    mods::init(app);
    packs::init(app);
    servers::init(app);
    settings::init(app);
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
