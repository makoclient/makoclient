use mako_mods::name_matches;
use mako_render::badge::Badge;
use mako_render::{Ui, rgb};
use mako_world::scoreboard::{SLOT_BELOW_NAME, Scoreboard};
use mako_world::{Entity, World};
use rustc_hash::FxHashMap;

use crate::boss::BossBar;
use crate::chat::{self, Span, Styled, Translations};
use crate::font::BitmapFont;
use crate::net_types::UiEvent;
use crate::scoreboard_ui::{Sidebar, TabList, formatted_name};
use crate::text::LabelLayout;
use crate::titles::{ActionBar, ActionLine, TitleState};
use crate::ui_style::UiStyle;

const WHITE: u32 = 0xffffff;

#[derive(Debug, Clone, PartialEq)]
pub struct TagSpans {
    pub name: Vec<Span>,
    pub name_layout: LabelLayout,
    pub below: Option<Vec<Span>>,
    pub below_layout: Option<LabelLayout>,
}

fn push_text(out: &mut Vec<Span>, span: &Span, range: std::ops::Range<usize>) {
    if !range.is_empty() {
        out.push(Span {
            text: span.text[range].to_string(),
            color: span.color,
            format: span.format,
        });
    }
}

fn mask_span(span: Span, local: &str, shown: &str) -> Vec<Span> {
    let matches = name_matches(&span.text, local);
    if matches.is_empty() {
        return vec![span];
    }
    let mut out = Vec::with_capacity(matches.len() * 2 + 1);
    let mut last = 0;
    for range in matches {
        push_text(&mut out, &span, last..range.start);
        out.extend(chat::legacy(shown, span.color));
        last = range.end;
    }
    push_text(&mut out, &span, last..span.text.len());
    out
}

pub fn mask_spans(spans: &mut Vec<Span>, local: &str, nick: Option<&str>) {
    let Some(shown) = nick else {
        return;
    };
    *spans = std::mem::take(spans)
        .into_iter()
        .flat_map(|span| mask_span(span, local, shown))
        .collect();
}

#[derive(Debug, Default)]
pub struct NameTags {
    key: Option<(u64, u64, u64, Option<String>, String)>,
    by_uuid: FxHashMap<u128, TagSpans>,
    own: Option<TagSpans>,
}

impl NameTags {
    pub fn sync(&mut self, world: &World, local: &str, nick: Option<&str>, font: &BitmapFont) {
        let players_gen = world.players.generation();
        let board_gen = world.scoreboard.generation();
        let font_gen = font.generation();
        if self.key.as_ref().is_some_and(|(pg, sg, fg, n, l)| {
            *pg == players_gen
                && *sg == board_gen
                && *fg == font_gen
                && n.as_deref() == nick
                && l == local
        }) {
            return;
        }
        self.key = Some((
            players_gen,
            board_gen,
            font_gen,
            nick.map(str::to_owned),
            local.to_owned(),
        ));
        self.by_uuid.clear();
        self.own = None;
        let board = &world.scoreboard;
        let below = board.objective_in_slot(SLOT_BELOW_NAME);
        let build = |owner: &str| {
            let mut name = formatted_name(board, owner);
            if owner == local {
                mask_spans(&mut name, local, nick);
            }
            let name_layout = LabelLayout::from_spans(font, &name);
            let below = below.map(|(objective, definition)| {
                let score = board.score(owner, objective).unwrap_or(0);
                chat::legacy(&format!("{score} {}", definition.display_name), rgb(WHITE))
            });
            let below_layout = below
                .as_deref()
                .map(|spans| LabelLayout::from_spans(font, spans));
            TagSpans {
                name,
                name_layout,
                below,
                below_layout,
            }
        };
        for info in world.players.iter() {
            self.by_uuid.insert(info.uuid, build(&info.name));
        }
        if !local.is_empty() {
            self.own = Some(build(local));
        }
    }

    /// The tag of the local player, built from the local name so it exists before the player list
    /// has an entry for it.
    pub fn own(&self) -> Option<&TagSpans> {
        self.own.as_ref()
    }

    pub fn get(&self, uuid: u128) -> Option<&TagSpans> {
        self.by_uuid.get(&uuid)
    }
}

/// `otherwise`: whether a player without a team has a tag. Those of teams stay when the rest of the screen is hidden.
pub fn name_tag_visible(board: &Scoreboard, local: &str, target: &str, otherwise: bool) -> bool {
    use mako_world::scoreboard::NameTagVisibility;
    let theirs = board.team_of(target);
    if let Some((their_name, team)) = theirs {
        let mine = board.team_of(local).map(|(name, _)| name);
        let same = mine == Some(their_name);
        match team.visibility {
            NameTagVisibility::Always => return true,
            NameTagVisibility::Never => return false,
            NameTagVisibility::HideForOtherTeams => return mine.is_none() || same,
            NameTagVisibility::HideForOwnTeam => return mine.is_none() || !same,
        }
    }
    otherwise
}

pub fn invisible_to_viewer(board: &Scoreboard, local: &str, target: &str, invisible: bool) -> bool {
    if !invisible {
        return false;
    }
    match (board.team_of(target), board.team_of(local)) {
        (Some((theirs, team)), Some((mine, _))) => {
            theirs != mine || !team.sees_friendly_invisibles()
        }
        _ => true,
    }
}

#[derive(Default)]
pub struct ServerUi {
    pub titles: TitleState,
    pub action_bar: ActionBar,
    pub boss: BossBar,
    pub tags: NameTags,
    pub sidebar: Sidebar,
    tab: TabList,
    tab_down: bool,
    header: Vec<Span>,
    footer: Vec<Span>,
    header_generation: u64,
    local_name: String,
    nick: Option<String>,
    style: UiStyle,
    badge_key: Option<BadgeKey>,
}

pub type BadgeKey = (u64, bool, Option<u128>);

impl ServerUi {
    pub fn set_badges(&mut self, key: BadgeKey, uuids: impl Iterator<Item = u128>) {
        if self.badge_key == Some(key) {
            return;
        }
        self.badge_key = Some(key);
        self.tab.set_badges(uuids);
    }

    pub fn has_badge(&self, uuid: u128) -> bool {
        self.tab.has_badge(uuid)
    }

    /// The badge drawn on the name tag of this player: none, the Mako one, or the gold owner one.
    pub fn badge_of(&self, uuid: u128) -> Badge {
        if !self.tab.has_badge(uuid) {
            Badge::None
        } else if crate::owner_badge::is_owner(uuid) {
            Badge::Owner
        } else {
            Badge::Mako
        }
    }

    pub fn local_name(&self) -> &str {
        &self.local_name
    }

    pub fn set_local_name(&mut self, name: &str) {
        self.local_name.clear();
        self.local_name.push_str(name);
    }

    pub fn set_nick(&mut self, text: Option<&str>) {
        if self.nick.as_deref() == text {
            return;
        }
        self.nick = text.map(str::to_owned);
    }

    pub fn mask_chat(&self, pieces: &mut Vec<Styled>) {
        let Some(shown) = self.nick.as_deref() else {
            return;
        };
        *pieces = std::mem::take(pieces)
            .into_iter()
            .flat_map(|piece| {
                let Styled { span, click, hover } = piece;
                mask_span(span, &self.local_name, shown)
                    .into_iter()
                    .map(move |span| Styled {
                        span,
                        click: click.clone(),
                        hover: hover.clone(),
                    })
            })
            .collect();
    }

    pub fn set_style(&mut self, style: UiStyle) {
        self.tab.heads = style.tab.heads;
        self.style = style;
    }

    pub fn moved_action_line(&self) -> Option<ActionLine<'_>> {
        if !self.style.action_bar_moved || !self.style.titles.action_bar {
            return None;
        }
        self.action_bar.line()
    }

    pub fn set_tab_down(&mut self, down: bool) {
        self.tab_down = down;
    }

    pub fn handle(&mut self, event: UiEvent, lang: &Translations) {
        match event {
            UiEvent::Title(action) => {
                self.titles.apply(&action, lang);
                self.titles.mask(&self.local_name, self.nick.as_deref());
            }
            UiEvent::ActionBar(json) => {
                self.action_bar.set(&json, lang);
                self.action_bar.mask(&self.local_name, self.nick.as_deref());
            }
            UiEvent::RainbowActionBar(json) => self.action_bar.set_rainbow(&json, lang),
            UiEvent::TabHeaderFooter { header, footer } => {
                self.header = chat::parse(&header, lang);
                self.footer = chat::parse(&footer, lang);
                self.header_generation += 1;
            }
            UiEvent::BossData { id, name, health } => self.boss.apply(id, name, health),
        }
    }

    pub fn sync(
        &mut self,
        world: &World,
        font: &BitmapFont,
        lang: &Translations,
        dt: f32,
        width: f32,
        boss_visible: impl Fn(&Entity) -> bool,
    ) {
        self.titles.advance(dt);
        self.action_bar.advance(dt);
        self.boss.update(&world.entities, lang, boss_visible);
        let nick = self.nick.as_deref();
        self.sidebar
            .sync(&world.scoreboard, &self.local_name, nick, font);
        self.tags.sync(world, &self.local_name, nick, font);
        if self.tab_down {
            self.tab.sync(
                &world.players,
                &world.scoreboard,
                (&self.local_name, nick),
                (self.header_generation, &self.header, &self.footer),
                width,
                font,
            );
        }
    }

    pub fn tab_open(&self) -> bool {
        self.tab_down
    }

    pub fn resolve_tab_faces(
        &mut self,
        slot_of: impl FnMut(&str) -> Option<u16>,
        own: Option<(u128, Option<u16>)>,
    ) {
        if self.tab_down {
            self.tab.resolve_faces(slot_of, own);
        }
    }

    pub fn draw(
        &self,
        ui: &mut Ui,
        font: &BitmapFont,
        covered: bool,
        layout: Option<(&mako_mods::ModConfig, bool)>,
    ) {
        let in_editor = layout.is_some_and(|(_, editing)| editing);
        if !self.style.board_editable || !in_editor {
            let placement = layout
                .filter(|_| self.style.board_editable)
                .and_then(|(config, _)| config.saved_placement(mako_mods::SCOREBOARD));
            self.sidebar.draw(ui, font, self.style.board, placement);
        }
        if !self.style.boss_editable || !in_editor {
            let placement = layout
                .filter(|_| self.style.boss_editable)
                .and_then(|(config, _)| config.saved_placement(mako_mods::BOSS_BAR));
            self.boss.draw(ui, font, self.style.boss, placement);
        }
        if !covered {
            if self.style.titles.action_bar && !self.style.action_bar_moved {
                self.action_bar.draw(ui, font);
            }
            self.titles.draw(ui, font, self.style.titles);
        }
        if self.tab_down {
            self.tab.draw(ui, font, self.style.tab);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::chat::Format;
    use mako_protocol::play::server_ui::TitleAction;
    use mako_world::scoreboard::{ObjectiveKind, ObjectiveMode, TeamAction, TeamInfo};
    use mako_world::{PlayerInfo, PlayerListUpdate};

    use super::*;

    fn world_with_teams() -> World {
        let mut world = World::new();
        let team = |visibility: &str, players: &[&str]| TeamAction::Create {
            info: TeamInfo {
                name_tag_visibility: visibility.into(),
                flags: 2,
                ..TeamInfo::default()
            },
            players: players.iter().map(|p| (*p).into()).collect(),
        };
        let board = &mut world.scoreboard;
        board.apply_team("mine", team("hideForOtherTeams", &["Me", "Ally"]));
        board.apply_team("enemy", team("hideForOtherTeams", &["Foe"]));
        board.apply_team("quiet", team("never", &["Shy"]));
        board.apply_team("loud", team("always", &["Loud"]));
        board.apply_team("inner", team("hideForOwnTeam", &["Mate"]));
        world
    }

    #[test]
    fn team_rules_decide_name_tag_visibility() {
        let world = world_with_teams();
        let board = &world.scoreboard;
        assert!(name_tag_visible(board, "Me", "Ally", true));
        assert!(!name_tag_visible(board, "Me", "Foe", true));
        assert!(!name_tag_visible(board, "Me", "Shy", true));
        assert!(name_tag_visible(board, "Me", "Loud", false));
        assert!(name_tag_visible(board, "Nobody", "Foe", true));
        assert!(name_tag_visible(board, "Me", "Stranger", true));
        assert!(!name_tag_visible(board, "Me", "Stranger", false));
        assert!(name_tag_visible(board, "Nobody", "Mate", true));
    }

    #[test]
    fn friendly_invisibles_are_only_seen_by_the_same_team() {
        let world = world_with_teams();
        let board = &world.scoreboard;
        assert!(!invisible_to_viewer(board, "Me", "Ally", true));
        assert!(invisible_to_viewer(board, "Me", "Foe", true));
        assert!(invisible_to_viewer(board, "Nobody", "Ally", true));
        assert!(!invisible_to_viewer(board, "Me", "Ally", false));
    }

    #[test]
    fn tag_cache_rebuilds_when_scores_or_players_change() {
        let mut world = world_with_teams();
        world.players.apply(PlayerListUpdate::Add(vec![PlayerInfo {
            uuid: 9,
            name: "Ally".into(),
            properties: Vec::new(),
            gamemode: 0,
            ping: 0,
            display_name: None,
            textures: None,
        }]));
        let font = BitmapFont::from_atlas(&[]);
        let mut tags = NameTags::default();
        tags.sync(&world, "", None, &font);
        assert!(tags.get(9).unwrap().below.is_none());
        world.scoreboard.apply_objective(
            "hp",
            ObjectiveMode::Create {
                display_name: "§cHP".into(),
                kind: ObjectiveKind::Integer,
            },
        );
        world.scoreboard.set_display(SLOT_BELOW_NAME, "hp");
        world.scoreboard.set_score("Ally", "hp", 17);
        tags.sync(&world, "", None, &font);
        let below = tags.get(9).unwrap().below.as_ref().unwrap();
        assert_eq!(chat::plain(below), "17 HP");
        assert!(tags.get(10).is_none());
    }

    #[test]
    fn own_name_in_chat_is_replaced_with_coloured_text() {
        let mut ui = ServerUi::default();
        ui.set_local_name("Notch");
        ui.set_nick(Some("§cYou§r"));
        let mut pieces = vec![Styled {
            span: Span {
                text: "<Notch> hi Notchy".into(),
                color: rgb(0xffffff),
                format: Format::default(),
            },
            click: None,
            hover: None,
        }];
        ui.mask_chat(&mut pieces);
        let text: String = pieces.iter().map(|p| p.span.text.as_str()).collect();
        assert_eq!(text, "<You> hi Notchy");
        assert_eq!(pieces[1].span.text, "You");
        assert_ne!(pieces[1].span.color, pieces[0].span.color);
        ui.set_nick(None);
        ui.mask_chat(&mut pieces);
        let text: String = pieces.iter().map(|p| p.span.text.as_str()).collect();
        assert_eq!(text, "<You> hi Notchy");
    }

    #[test]
    fn events_reach_the_right_component() {
        let lang = Translations::default();
        let mut ui = ServerUi::default();
        ui.set_local_name("Me");
        ui.handle(
            UiEvent::Title(TitleAction::Title("{\"text\":\"T\"}".into())),
            &lang,
        );
        ui.handle(UiEvent::ActionBar("{\"text\":\"A\"}".into()), &lang);
        ui.handle(
            UiEvent::TabHeaderFooter {
                header: "{\"text\":\"H\"}".into(),
                footer: "{\"text\":\"F\"}".into(),
            },
            &lang,
        );
        ui.handle(
            UiEvent::BossData {
                id: 1,
                name: None,
                health: Some(3.0),
            },
            &lang,
        );
        assert!(ui.titles.is_showing() && ui.action_bar.is_showing());
        assert_eq!(chat::plain(&ui.header), "H");
        assert_eq!(chat::plain(&ui.footer), "F");
        let world = World::new();
        let font = BitmapFont::from_atlas(&[]);
        ui.set_tab_down(true);
        ui.sync(&world, &font, &lang, 0.016, 427.0, |_| true);
        let mut canvas = Ui::new();
        canvas.begin(854, 480, 2.0);
        ui.draw(&mut canvas, &font, false, None);
        assert_eq!(ui.local_name(), "Me");
        ui.set_local_name("You");
        assert_eq!(ui.local_name(), "You");
    }

    #[test]
    fn a_moved_action_bar_is_drawn_by_the_hud_not_here() {
        let lang = Translations::default();
        let mut ui = ServerUi::default();
        ui.handle(UiEvent::ActionBar("{\"text\":\"A\"}".into()), &lang);
        assert!(ui.moved_action_line().is_none());
        let mut style = UiStyle {
            action_bar_moved: true,
            ..UiStyle::default()
        };
        ui.set_style(style);
        assert!(ui.moved_action_line().is_some());
        style.titles.action_bar = false;
        ui.set_style(style);
        assert!(ui.moved_action_line().is_none());
    }

    #[test]
    fn badges_change_only_with_a_new_key() {
        let mut ui = ServerUi::default();
        ui.set_badges((1, true, None), [5].into_iter());
        assert!(ui.has_badge(5));
        ui.set_badges((1, true, None), [6].into_iter());
        assert!(ui.has_badge(5));
        assert!(!ui.has_badge(6));
        ui.set_badges((1, false, None), std::iter::empty());
        assert!(!ui.has_badge(5));
    }

    #[test]
    fn the_own_tag_exists_without_a_list_entry_and_ignores_team_visibility() {
        let mut world = World::new();
        world.scoreboard.apply_team(
            "a",
            TeamAction::Create {
                info: TeamInfo {
                    prefix: "§a[VIP] ".into(),
                    name_tag_visibility: "never".into(),
                    ..TeamInfo::default()
                },
                players: vec!["Me".into()],
            },
        );
        let font = BitmapFont::from_atlas(&[]);
        let mut tags = NameTags::default();
        tags.sync(&world, "Me", None, &font);
        assert_eq!(chat::plain(&tags.own().unwrap().name), "[VIP] Me");
        tags.sync(&world, "You", None, &font);
        assert_eq!(chat::plain(&tags.own().unwrap().name), "You");
    }

    #[test]
    fn owners_get_the_gold_badge_and_other_mako_players_the_blue_one() {
        let mut ui = ServerUi::default();
        ui.set_badges((9, true, None), [0xc001, 0xc002].into_iter());
        crate::owner_badge::remember(&[0xc002], &[(0xc002, true)]);
        assert_eq!(ui.badge_of(0xc001), Badge::Mako);
        assert_eq!(ui.badge_of(0xc002), Badge::Owner);
        assert_eq!(ui.badge_of(0xc003), Badge::None);
    }
}
