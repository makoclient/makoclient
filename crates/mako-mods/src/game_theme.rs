//! The look the game currently uses, read from its saved mod settings, and the launcher look that fits it.

use std::path::Path;

use crate::config::{DEFAULT_ACCENT, MenuTheme, ModConfig};
use crate::launcher_theme::{LauncherPalette, LauncherTheme};

const MODS_DIR: &str = "mods";

pub const BRAND_BLUE: u32 = 0x0a74d2;
pub const BRAND_LIGHT_BLUE: u32 = 0x55a8ec;

/// The blue parts of the logo and the second word of the lockup for an accent colour, kept light enough to
/// show on a dark surface and dark enough to stay apart from the logo's light body.
pub fn logo_colors(accent: u32) -> (u32, u32) {
    let accent = accent & 0xff_ffff;
    if accent == BRAND_BLUE {
        return (BRAND_BLUE, BRAND_LIGHT_BLUE);
    }
    let shade = within(accent, 0.1, 0.45);
    (shade, within(blend(shade, 0xffffff, 0.3), 0.25, 0.75))
}

fn blend(from: u32, to: u32, amount: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        let a = ((from >> shift) & 0xff) as f32;
        let b = ((to >> shift) & 0xff) as f32;
        out | (((a + (b - a) * amount).round() as u32) << shift)
    })
}

fn luminance(color: u32) -> f32 {
    [(16, 0.2126), (8, 0.7152), (0, 0.0722)]
        .into_iter()
        .map(|(shift, weight)| {
            let c = ((color >> shift) & 0xff) as f32 / 255.0;
            weight
                * if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
        })
        .sum()
}

fn within(color: u32, low: f32, high: f32) -> u32 {
    let light = luminance(color);
    let target = if light < low {
        0xffffff
    } else if light > high {
        0
    } else {
        return color;
    };
    (1..20)
        .map(|step| blend(color, target, step as f32 / 20.0))
        .find(|mixed| (low..=high).contains(&luminance(*mixed)))
        .unwrap_or(color)
}

impl ModConfig {
    /// The accent the logo takes: the shown theme's, else a custom accent, else the menu preset's.
    pub fn logo_accent(&self, theme_accent: Option<u32>) -> u32 {
        let accent = self.accent & 0xff_ffff;
        theme_accent
            .or((accent != DEFAULT_ACCENT).then_some(accent))
            .or_else(|| preset_palette(self.menu_theme).accent)
            .unwrap_or(BRAND_BLUE)
    }
}

/// What a `.makotheme` leaves in the game's settings: the menu preset and the accent colour. The launcher section
/// of a theme is not stored there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameTheme {
    pub menu_theme: MenuTheme,
    pub accent: u32,
}

impl GameTheme {
    pub fn from_config(config: &ModConfig) -> Self {
        Self {
            menu_theme: config.menu_theme,
            accent: config.accent & 0xff_ffff,
        }
    }

    /// The theme of the player who played last: the newest settings file in the `mods` folder of the game's
    /// config folder. `None` when there is no readable file, so a new install keeps the default look.
    pub fn read(config_dir: &Path) -> Option<Self> {
        let newest = std::fs::read_dir(config_dir.join(MODS_DIR))
            .ok()?
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
            .filter_map(|entry| {
                let meta = entry.metadata().ok().filter(std::fs::Metadata::is_file)?;
                Some((meta.modified().ok()?, entry.path()))
            })
            .max()?;
        ModConfig::load(&newest.1)
            .ok()
            .map(|config| Self::from_config(&config))
    }

    /// The launcher look for the menu preset. A custom accent colour replaces the preset's.
    pub fn launcher(&self) -> LauncherTheme {
        let mut palette = preset_palette(self.menu_theme);
        self.tint(&mut palette);
        LauncherTheme {
            palette,
            ..LauncherTheme::default()
        }
    }

    /// Puts a custom accent colour over a palette.
    pub fn tint(&self, palette: &mut LauncherPalette) {
        if self.accent != DEFAULT_ACCENT {
            palette.accent = Some(self.accent);
            palette.accent_hover = None;
            palette.accent_bright = None;
        }
    }
}

fn preset_palette(theme: MenuTheme) -> LauncherPalette {
    let colors = |[
        bg,
        surface,
        surface_hover,
        text,
        text_dim,
        accent,
        accent_hover,
        accent_bright,
    ]: [u32; 8]| LauncherPalette {
        bg: Some(bg),
        surface: Some(surface),
        surface_hover: Some(surface_hover),
        text: Some(text),
        text_dim: Some(text_dim),
        accent: Some(accent),
        accent_hover: Some(accent_hover),
        accent_bright: Some(accent_bright),
        ..LauncherPalette::default()
    };
    match theme {
        MenuTheme::Default => LauncherPalette::default(),
        MenuTheme::Sakura => colors([
            0xffe3ec, 0xfff8fa, 0xffcfde, 0x43162c, 0xa03a66, 0xf0447f, 0xe63a76, 0xd62a68,
        ]),
        MenuTheme::Autumn => colors([
            0xffe8cc, 0xfffaf2, 0xffd6a3, 0x4a1c0c, 0x9a4a1c, 0xe8541a, 0xdc4c14, 0xc4400c,
        ]),
        MenuTheme::Winter => colors([
            0xdcecff, 0xfafdff, 0xbfdcff, 0x0e2850, 0x2f62a3, 0x1f7fe6, 0x1a74d8, 0x1263c2,
        ]),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn config(menu_theme: MenuTheme, accent: u32) -> ModConfig {
        let mut config = ModConfig::default();
        config.menu_theme = menu_theme;
        config.accent = accent;
        config
    }

    #[test]
    fn the_default_menu_keeps_the_default_launcher_look() {
        let theme = GameTheme::from_config(&config(MenuTheme::Default, DEFAULT_ACCENT));
        assert_eq!(theme.launcher(), LauncherTheme::default());
    }

    #[test]
    fn every_preset_has_its_own_palette() {
        let palettes: Vec<_> = MenuTheme::ALL
            .iter()
            .map(|theme| GameTheme::from_config(&config(*theme, DEFAULT_ACCENT)).launcher())
            .collect();
        for (i, a) in palettes.iter().enumerate() {
            for b in &palettes[i + 1..] {
                assert_ne!(a, b);
            }
        }
        let sakura = &palettes[1].palette;
        assert_eq!(sakura.accent, Some(0xf0447f));
        assert!(sakura.bg.is_some() && sakura.surface.is_some() && sakura.text.is_some());
    }

    #[test]
    fn the_logo_follows_the_theme_the_accent_and_the_preset() {
        let plain = config(MenuTheme::Default, DEFAULT_ACCENT);
        assert_eq!(plain.logo_accent(None), BRAND_BLUE);
        assert_eq!(plain.logo_accent(Some(0x123456)), 0x123456);
        let sakura = config(MenuTheme::Sakura, DEFAULT_ACCENT);
        assert_eq!(sakura.logo_accent(None), 0xf0447f);
        let custom = config(MenuTheme::Sakura, 0x445566);
        assert_eq!(custom.logo_accent(None), 0x445566);
        assert_eq!(custom.logo_accent(Some(0x123456)), 0x123456);
    }

    #[test]
    fn logo_colors_stay_readable_on_any_accent() {
        assert_eq!(logo_colors(BRAND_BLUE), (BRAND_BLUE, BRAND_LIGHT_BLUE));
        assert_eq!(logo_colors(0xe0508a).0, 0xe0508a);
        for accent in [0x000000, 0x101040, 0xffffff, 0xf2e6a0, 0xff0000, 0x0000ff] {
            let (shade, word) = logo_colors(accent);
            assert!((0.1..=0.45).contains(&luminance(shade)), "{accent:06x}");
            assert!((0.25..=0.75).contains(&luminance(word)), "{accent:06x}");
        }
    }

    #[test]
    fn a_custom_accent_replaces_the_preset_accent() {
        let theme = GameTheme::from_config(&config(MenuTheme::Winter, 0x123456));
        assert_eq!(theme.launcher().palette.accent, Some(0x123456));
        assert_eq!(theme.launcher().palette.bg, Some(0xdcecff));
        assert_eq!(theme.launcher().palette.accent_hover, None);
        assert_eq!(theme.launcher().palette.accent_bright, None);
        let plain = GameTheme::from_config(&config(MenuTheme::Default, 0x123456));
        assert_eq!(plain.launcher().palette.accent, Some(0x123456));
        assert_eq!(plain.launcher().palette.bg, None);
    }

    #[test]
    fn reads_the_newest_settings_file() {
        let dir = std::env::temp_dir().join(format!("mako-game-theme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(GameTheme::read(&dir), None);
        let mods = dir.join(MODS_DIR);
        std::fs::create_dir_all(&mods).unwrap();
        assert_eq!(GameTheme::read(&dir), None);
        config(MenuTheme::Autumn, DEFAULT_ACCENT)
            .save(&mods.join("old.json"))
            .unwrap();
        std::fs::write(mods.join("notes.txt"), b"x").unwrap();
        assert_eq!(
            GameTheme::read(&dir).map(|theme| theme.menu_theme),
            Some(MenuTheme::Autumn)
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        config(MenuTheme::Sakura, 0x445566)
            .save(&mods.join("new.json"))
            .unwrap();
        assert_eq!(
            GameTheme::read(&dir),
            Some(GameTheme {
                menu_theme: MenuTheme::Sakura,
                accent: 0x445566
            })
        );
        std::fs::write(mods.join("new.json"), b"not json").unwrap();
        assert_eq!(GameTheme::read(&dir), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
