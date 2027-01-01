//! What the Settings page shows and what each control changes. Pure: no Slint, no files, so it is tested here.
//!
//! Names, defaults and rules come from `mako_launcher_core::preferences`; this module only maps them to controls.

use mako_launcher_core::preferences::{GraphicsApi, MAX_SOUND_VOLUME, Preferences};
use mako_launcher_core::servers::Saved;
use mako_launcher_core::update::Channel;

use crate::appearance::{Preview, ThemeEntry};
use crate::builtin_themes;

/// The label of the "Start in" choice that opens the main menu, as the web launcher words it.
pub const TITLE_SCREEN: &str = "Title screen";
/// The label of the "Graphics API" choice that leaves the pick to the game.
pub const AUTOMATIC: &str = "Automatic";
/// The label of the "Theme" choice that keeps the standard look.
pub const DEFAULT_THEME: &str = "Default";

/// The line under the Default theme's name on its card.
pub const BUILT_IN: &str = "Built in";

/// One card in the theme picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeCard {
    pub name: String,
    /// "by <author>", or empty.
    pub byline: String,
    pub preview: Preview,
}

/// The error the web launcher shows for a bad player name.
pub const NAME_ERROR: &str = "Use 3–16 letters, numbers or underscores for the player name.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub player_name: String,
    pub checker: bool,
    pub start_labels: Vec<String>,
    /// The saved server address behind each label; `None` is the title screen.
    pub start_values: Vec<Option<String>>,
    pub start_index: usize,
    pub keep_open: bool,
    pub vertical_sync: bool,
    pub api_labels: Vec<&'static str>,
    pub api_values: Vec<Option<GraphicsApi>>,
    pub api_index: usize,
    pub crash_reports: bool,
    pub daily_count: bool,
    pub analytics: bool,
    pub all_off: bool,
    pub auto_update: bool,
    pub channel: Channel,
    pub game_version: String,
    pub theme_labels: Vec<String>,
    /// The card of each choice in `theme_labels`, in the same order.
    pub theme_cards: Vec<ThemeCard>,
    /// The installed theme behind each label; `None` is the default look.
    pub theme_values: Vec<Option<String>>,
    pub theme_index: usize,
    /// The chosen theme is a file of the player's own, which the Theme Studio can open.
    pub theme_editable: bool,
    /// Author and tags of the chosen theme.
    pub theme_detail: String,
    pub light_launcher: bool,
    pub match_game_theme: bool,
    pub sound_volume: u8,
}

pub fn api_name(api: GraphicsApi) -> &'static str {
    match api {
        GraphicsApi::Dx12 => "DirectX 12",
        GraphicsApi::Vulkan => "Vulkan",
        GraphicsApi::Gl => "OpenGL",
        GraphicsApi::Metal => "Metal",
    }
}

impl Model {
    pub fn build(preferences: &Preferences, saved: &[Saved], themes: &[ThemeEntry]) -> Self {
        let mut start_labels = vec![TITLE_SCREEN.to_owned()];
        let mut start_values = vec![None];
        for server in saved {
            // A name that two saved servers share (the game's default "Minecraft Server") says which one by
            // its address too.
            let shared = saved
                .iter()
                .filter(|other| other.name.trim() == server.name.trim())
                .count()
                > 1;
            start_labels.push(if server.name.trim().is_empty() {
                server.address.clone()
            } else if shared {
                format!("{} ({})", server.name.trim(), server.address)
            } else {
                server.name.clone()
            });
            start_values.push(Some(server.address.clone()));
        }
        // A start server that is no longer saved stays choosable, so opening the page never changes it.
        if let Some(address) = &preferences.start_server
            && !start_values.iter().flatten().any(|saved| saved == address)
        {
            start_labels.push(address.clone());
            start_values.push(Some(address.clone()));
        }
        let start_index = start_values
            .iter()
            .position(|value| *value == preferences.start_server)
            .unwrap_or(0);
        let mut api_labels = vec![AUTOMATIC];
        let mut api_values = vec![None];
        for api in GraphicsApi::offered() {
            api_labels.push(api_name(*api));
            api_values.push(Some(*api));
        }
        let api_index = api_values
            .iter()
            .position(|value| *value == preferences.graphics_api)
            .unwrap_or(0);
        let mut theme_labels = vec![DEFAULT_THEME.to_owned()];
        let mut theme_values = vec![None];
        let mut theme_cards = vec![ThemeCard {
            name: DEFAULT_THEME.to_owned(),
            byline: BUILT_IN.to_owned(),
            preview: Preview::default(),
        }];
        for theme in themes {
            theme_labels.push(theme.label());
            theme_values.push(Some(theme.id.clone()));
            theme_cards.push(ThemeCard {
                name: theme.name.clone(),
                byline: match &theme.author {
                    _ if builtin_themes::by_id(&theme.id).is_some() => BUILT_IN.to_owned(),
                    Some(author) => format!("by {author}"),
                    None => String::new(),
                },
                preview: theme.preview.clone(),
            });
        }
        // A chosen theme that is no longer installed reads as Default; the saved choice is left alone.
        let theme_index = theme_values
            .iter()
            .position(|value| *value == preferences.launcher_theme)
            .unwrap_or(0);
        let theme_detail = themes
            .iter()
            .find(|theme| Some(&theme.id) == preferences.launcher_theme.as_ref())
            .map(ThemeEntry::detail)
            .unwrap_or_default();
        Self {
            player_name: preferences.player_name.clone(),
            checker: preferences.checker,
            start_labels,
            start_values,
            start_index,
            keep_open: preferences.keep_open,
            vertical_sync: preferences.vertical_sync,
            api_labels,
            api_values,
            api_index,
            crash_reports: preferences.crash_reports,
            daily_count: preferences.daily_count,
            analytics: preferences.analytics_allowed(),
            all_off: !Change::SendNothing.changes(preferences),
            auto_update: preferences.auto_update,
            channel: preferences.update_channel,
            game_version: preferences.game_version.clone(),
            theme_labels,
            theme_cards,
            theme_values,
            theme_index,
            theme_editable: theme_index > 0
                && preferences
                    .launcher_theme
                    .as_deref()
                    .is_none_or(|id| builtin_themes::by_id(id).is_none()),
            theme_detail,
            light_launcher: preferences.light_launcher,
            match_game_theme: preferences.match_game_theme,
            sound_volume: preferences.sound_volume,
        }
    }
}

/// One change to the preferences, with the words the web launcher uses when saving it fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    PlayerName(String),
    Checker(bool),
    StartServer(Option<String>),
    KeepOpen(bool),
    VerticalSync(bool),
    GraphicsApi(Option<GraphicsApi>),
    CrashReports(bool),
    DailyCount(bool),
    Analytics(bool),
    AutoUpdate(bool),
    Channel(Channel),
    /// An installed theme by file name; `None` is the default look.
    LauncherTheme(Option<String>),
    LightLauncher(bool),
    MatchGameTheme(bool),
    SoundVolume(u8),
    /// One switch for everything the game may send on its own. Update checks and the beta access check are not
    /// telemetry and stay as they are.
    SendNothing,
}

impl Change {
    pub fn label(&self) -> &'static str {
        match self {
            Self::PlayerName(_) => "the player name",
            Self::Checker(_) => "checker textures",
            Self::StartServer(_) => "where PLAY starts",
            Self::KeepOpen(_) => "the launcher window",
            Self::VerticalSync(_) => "vertical sync",
            Self::GraphicsApi(_) => "the graphics API",
            Self::CrashReports(_) => "crash reports",
            Self::DailyCount(_) => "the player count",
            Self::Analytics(_) => "usage statistics and benchmark results",
            Self::AutoUpdate(_) => "automatic updates",
            Self::Channel(_) => "the update channel",
            Self::LauncherTheme(_) => "the launcher theme",
            Self::LightLauncher(_) => "the light launcher setting",
            Self::MatchGameTheme(_) => "matching the game theme",
            Self::SoundVolume(_) => "the sound volume",
            Self::SendNothing => "the privacy settings",
        }
    }

    pub fn apply(&self, preferences: &mut Preferences) {
        match self {
            Self::PlayerName(name) => preferences.player_name.clone_from(name),
            Self::Checker(on) => preferences.checker = *on,
            Self::StartServer(address) => preferences.start_server.clone_from(address),
            Self::KeepOpen(on) => preferences.keep_open = *on,
            Self::VerticalSync(on) => preferences.vertical_sync = *on,
            Self::GraphicsApi(api) => preferences.graphics_api = *api,
            Self::CrashReports(on) => preferences.crash_reports = *on,
            Self::DailyCount(on) => preferences.daily_count = *on,
            Self::Analytics(on) => preferences.answer_analytics(*on),
            Self::AutoUpdate(on) => preferences.auto_update = *on,
            Self::Channel(channel) => preferences.update_channel = *channel,
            Self::LauncherTheme(theme) => preferences.launcher_theme.clone_from(theme),
            Self::LightLauncher(on) => preferences.light_launcher = *on,
            Self::MatchGameTheme(on) => preferences.match_game_theme = *on,
            Self::SoundVolume(volume) => {
                preferences.sound_volume = (*volume).min(MAX_SOUND_VOLUME);
            }
            Self::SendNothing => {
                preferences.crash_reports = false;
                preferences.daily_count = false;
                preferences.answer_analytics(false);
            }
        }
    }

    pub fn changes(&self, preferences: &Preferences) -> bool {
        let mut next = preferences.clone();
        self.apply(&mut next);
        next != *preferences
    }

    /// Checks the one thing a control can get wrong before anything is saved.
    pub fn check(&self) -> Result<(), &'static str> {
        if let Self::PlayerName(name) = self {
            let probe = Preferences {
                player_name: name.clone(),
                ..Preferences::default()
            };
            if probe.validate().is_err() {
                return Err(NAME_ERROR);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_what_we_send_names_every_kind_of_data() {
        // What docs/data-we-send.md lists for the launcher and the game.
        let page = include_str!("../../../ui/pages/settings.slint");
        let list = page
            .split_once("This is the full list.")
            .and_then(|(_, rest)| rest.split_once("SettingsState.section == 3"))
            .map(|(list, _)| list)
            .unwrap_or_default();
        for term in [
            "with Automatic updates off",
            "github.com",
            "Crash reports",
            "playing now",
            "Usage statistics",
            "Quick setup",
            "Beta access",
            "hat you wear",
            "Mako Coins",
            "minutes you played on each day",
            "Discord ID",
            "Release notes",
            "cape catalog",
            "Mojang",
            "Modrinth",
            "peakstone.app",
            "resource pack",
            "open to your network",
        ] {
            assert!(list.contains(term), "{term}");
        }
    }

    fn saved(name: &str, address: &str) -> Saved {
        Saved {
            index: 0,
            name: name.into(),
            address: address.into(),
            icon: None,
        }
    }

    #[test]
    fn defaults_match_the_web_launcher() {
        let model = Model::build(&Preferences::default(), &[], &[]);
        assert_eq!(model.start_labels, [TITLE_SCREEN]);
        assert_eq!(model.start_index, 0);
        assert!(!model.keep_open);
        assert!(model.vertical_sync);
        assert_eq!(model.api_labels[0], AUTOMATIC);
        assert_eq!(model.api_index, 0);
        assert!(model.crash_reports && model.daily_count);
        assert!(!model.analytics);
        assert!(!model.all_off, "usage statistics are still unasked");
        assert!(model.auto_update);
        assert_eq!(model.channel, Channel::Stable);
    }

    #[test]
    fn servers_with_the_same_name_show_their_address() {
        let servers = [
            saved("Minecraft Server", "a.example"),
            saved("Minecraft Server", "b.example:25570"),
            saved("Hills", "hills.example"),
        ];
        let model = Model::build(&Preferences::default(), &servers, &[]);
        assert_eq!(
            model.start_labels,
            [
                TITLE_SCREEN,
                "Minecraft Server (a.example)",
                "Minecraft Server (b.example:25570)",
                "Hills"
            ]
        );
    }

    #[test]
    fn saved_servers_are_choices_and_an_unsaved_start_server_is_kept() {
        let servers = [saved("Home", "home.example:25565"), saved("", "b.example")];
        let preferences = Preferences {
            start_server: Some("b.example".into()),
            ..Preferences::default()
        };
        let model = Model::build(&preferences, &servers, &[]);
        assert_eq!(model.start_labels, [TITLE_SCREEN, "Home", "b.example"]);
        assert_eq!(model.start_index, 2);
        let gone = Preferences {
            start_server: Some("gone.example".into()),
            ..Preferences::default()
        };
        let model = Model::build(&gone, &servers, &[]);
        assert_eq!(
            model.start_labels.last().map(String::as_str),
            Some("gone.example")
        );
        assert_eq!(model.start_index, 3);
        assert_eq!(
            model.start_values[model.start_index].as_deref(),
            Some("gone.example")
        );
    }

    #[test]
    fn graphics_choices_are_the_ones_this_system_offers() {
        let api = GraphicsApi::offered()[GraphicsApi::offered().len() - 1];
        let preferences = Preferences {
            graphics_api: Some(api),
            ..Preferences::default()
        };
        let model = Model::build(&preferences, &[], &[]);
        assert_eq!(model.api_values.len(), GraphicsApi::offered().len() + 1);
        assert_eq!(model.api_values[model.api_index], Some(api));
        assert_eq!(model.api_labels[model.api_index], api_name(api));
    }

    #[test]
    fn turn_all_off_clears_the_three_sends_and_then_reads_as_off() {
        let mut preferences = Preferences::default();
        assert!(Change::SendNothing.changes(&preferences));
        Change::SendNothing.apply(&mut preferences);
        assert!(!preferences.crash_reports && !preferences.daily_count);
        assert_eq!(preferences.analytics, Some(false));
        assert!(Model::build(&preferences, &[], &[]).all_off);
        assert!(!Change::SendNothing.changes(&preferences));
        Change::Analytics(true).apply(&mut preferences);
        assert!(!Model::build(&preferences, &[], &[]).all_off);
    }

    #[test]
    fn each_change_sets_its_own_preference() {
        let mut preferences = Preferences::default();
        Change::Checker(true).apply(&mut preferences);
        Change::KeepOpen(true).apply(&mut preferences);
        Change::VerticalSync(false).apply(&mut preferences);
        Change::AutoUpdate(false).apply(&mut preferences);
        Change::Channel(Channel::Experimental).apply(&mut preferences);
        Change::StartServer(Some("a.example".into())).apply(&mut preferences);
        Change::PlayerName("Jan1k".into()).apply(&mut preferences);
        assert!(preferences.checker && preferences.keep_open && !preferences.vertical_sync);
        assert!(!preferences.auto_update);
        assert_eq!(preferences.update_channel, Channel::Experimental);
        assert_eq!(preferences.start_server.as_deref(), Some("a.example"));
        assert_eq!(preferences.player_name, "Jan1k");
        assert!(!Change::KeepOpen(true).changes(&preferences));
    }

    #[test]
    fn player_names_follow_the_core_rule() {
        for name in ["ab", "a name", "abcdefghijklmnopq", "Žralok", ""] {
            assert_eq!(
                Change::PlayerName(name.into()).check(),
                Err(NAME_ERROR),
                "{name}"
            );
        }
        assert_eq!(Change::PlayerName("Jan_1k".into()).check(), Ok(()));
        assert_eq!(Change::Checker(true).check(), Ok(()));
    }

    fn entry(id: &str, name: &str) -> ThemeEntry {
        ThemeEntry {
            id: id.into(),
            name: name.into(),
            author: Some("Tester".into()),
            tags: vec!["nature".into(), "cute".into()],
            preview: Preview::default(),
        }
    }

    #[test]
    fn themes_are_choices_after_default_and_the_saved_one_is_selected() {
        let themes = [entry("a.makotheme", "Alpha"), entry("b.makotheme", "Beta")];
        let model = Model::build(&Preferences::default(), &[], &themes);
        assert_eq!(
            model.theme_labels,
            [DEFAULT_THEME, "Alpha by Tester", "Beta by Tester"]
        );
        let cards: Vec<_> = model
            .theme_cards
            .iter()
            .map(|card| (card.name.as_str(), card.byline.as_str()))
            .collect();
        assert_eq!(
            cards,
            [
                (DEFAULT_THEME, BUILT_IN),
                ("Alpha", "by Tester"),
                ("Beta", "by Tester")
            ]
        );
        assert_eq!(model.theme_index, 0);
        assert_eq!(model.theme_detail, "");
        assert!(!model.light_launcher);
        let chosen = Preferences {
            launcher_theme: Some("b.makotheme".into()),
            light_launcher: true,
            ..Preferences::default()
        };
        let model = Model::build(&chosen, &[], &themes);
        assert_eq!(model.theme_index, 2);
        assert_eq!(model.theme_values[2].as_deref(), Some("b.makotheme"));
        assert_eq!(model.theme_detail, "by Tester · nature, cute");
        assert!(model.light_launcher);
        let gone = Preferences {
            launcher_theme: Some("gone.makotheme".into()),
            ..Preferences::default()
        };
        assert_eq!(Model::build(&gone, &[], &themes).theme_index, 0);
    }

    #[test]
    fn theme_changes_are_saved_in_the_preferences() {
        let mut preferences = Preferences::default();
        assert_eq!(preferences.launcher_theme, None);
        assert!(!preferences.light_launcher);
        assert!(Change::LauncherTheme(Some("a.makotheme".into())).changes(&preferences));
        Change::LauncherTheme(Some("a.makotheme".into())).apply(&mut preferences);
        Change::LightLauncher(true).apply(&mut preferences);
        assert_eq!(preferences.launcher_theme.as_deref(), Some("a.makotheme"));
        assert!(preferences.light_launcher);
        assert!(!Change::LauncherTheme(Some("a.makotheme".into())).changes(&preferences));
        Change::LauncherTheme(None).apply(&mut preferences);
        assert_eq!(preferences.launcher_theme, None);
        let json = serde_json::to_string(&preferences).unwrap();
        let back: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(back, preferences);
        let old: Preferences = serde_json::from_str(r#"{"player_name":"MakoDev"}"#).unwrap();
        assert_eq!((old.launcher_theme, old.light_launcher), (None, false));
        assert_eq!((old.match_game_theme, old.sound_volume), (false, 60));
    }

    #[test]
    fn game_theme_and_sound_volume_are_saved_and_clamped() {
        let mut preferences = Preferences::default();
        assert!(Change::MatchGameTheme(true).changes(&preferences));
        Change::MatchGameTheme(true).apply(&mut preferences);
        Change::SoundVolume(30).apply(&mut preferences);
        let model = Model::build(&preferences, &[], &[]);
        assert!(model.match_game_theme);
        assert_eq!(model.sound_volume, 30);
        assert!(!Change::SoundVolume(30).changes(&preferences));
        Change::SoundVolume(250).apply(&mut preferences);
        assert_eq!(preferences.sound_volume, 100);
        assert!(preferences.validate().is_ok());
    }
}
