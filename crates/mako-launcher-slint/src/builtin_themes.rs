//! The four Mako themes the launcher ships, one for each menu theme of the game.

use mako_mods::{MenuTheme, ThemeBundle};

pub struct Builtin {
    pub preset: MenuTheme,
    pub id: &'static str,
    pub name: &'static str,
    pub bytes: &'static [u8],
}

impl Builtin {
    pub fn bundle(&self) -> Option<ThemeBundle> {
        ThemeBundle::from_bytes(self.bytes.to_vec()).ok()
    }
}

pub const ALL: [Builtin; 4] = [
    Builtin {
        preset: MenuTheme::Default,
        id: "mako-pixel.makotheme",
        name: "Mako",
        bytes: include_bytes!("../../../brand/pixel-themes/themes/mako-pixel.makotheme"),
    },
    Builtin {
        preset: MenuTheme::Sakura,
        id: "sakura-pixel.makotheme",
        name: "Sakura",
        bytes: include_bytes!("../../../brand/pixel-themes/themes/sakura-pixel.makotheme"),
    },
    Builtin {
        preset: MenuTheme::Autumn,
        id: "autumn-pixel.makotheme",
        name: "Autumn",
        bytes: include_bytes!("../../../brand/pixel-themes/themes/autumn-pixel.makotheme"),
    },
    Builtin {
        preset: MenuTheme::Winter,
        id: "winter-pixel.makotheme",
        name: "Winter",
        bytes: include_bytes!("../../../brand/pixel-themes/themes/winter-pixel.makotheme"),
    },
];

pub fn by_id(id: &str) -> Option<&'static Builtin> {
    ALL.iter().find(|builtin| builtin.id == id)
}

pub fn of(preset: MenuTheme) -> Option<&'static Builtin> {
    ALL.iter().find(|builtin| builtin.preset == preset)
}
