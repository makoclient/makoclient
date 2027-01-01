use std::cell::RefCell;
use std::rc::Rc;

use mako_mods::{Placement, name_matches};
use mako_render::badge::Badge;
use mako_render::{Kept, Ui, rgb};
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
use crate::ui_style::{BoardStyle, UiStyle};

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

/// The world's players and scoreboard, the font, the nickname and the local name.
type TagsKey = (u64, u64, u64, Option<String>, String);

#[derive(Debug, Default)]
pub struct NameTags {
    key: Option<TagsKey>,
    /// Built when they are first asked for: a lobby lists hundreds of players and a score can
    /// change every tick, but only the players in sight show a tag.
    by_uuid: RefCell<FxHashMap<u128, Rc<TagSpans>>>,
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
        self.by_uuid.get_mut().clear();
        self.own = (!local.is_empty()).then(|| self.build(world, font, local));
    }

    fn build(&self, world: &World, font: &BitmapFont, owner: &str) -> TagSpans {
        let board = &world.scoreboard;
        let mut name = formatted_name(board, owner);
        if let Some((.., nick, local)) = &self.key
            && owner == local
        {
            mask_spans(&mut name, local, nick.as_deref());
        }
        let name_layout = LabelLayout::from_spans(font, &name);
        let below = board
            .objective_in_slot(SLOT_BELOW_NAME)
            .map(|(objective, definition)| {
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
    }

    /// The tag of the local player, built from the local name so it exists before the player list
    /// has an entry for it.
    pub fn own(&self) -> Option<&TagSpans> {
        self.own.as_ref()
    }

    /// The tag of a player in the player list. `world` and `font` are those of the last `sync`.
    pub fn get(&self, world: &World, font: &BitmapFont, uuid: u128) -> Option<Rc<TagSpans>> {
        let info = world.players.get(uuid)?;
        let mut tags = self.by_uuid.borrow_mut();
        let tag = tags
            .entry(uuid)
            .or_insert_with(|| Rc::new(self.build(world, font, &info.name)));
        Some(Rc::clone(tag))
    }
}

pub fn name_tag_visible(board: &Scoreboard, local: &str, target: &str, invisible: bool) -> bool {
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
    !invisible
}

const OWN_COPY_REACH: f64 = 3.0;

pub fn is_own_copy(local: &str, name: &str, at: [f64; 3], feet: [f64; 3]) -> bool {
    let apart: f64 = (0..3).map(|axis| (at[axis] - feet[axis]).powi(2)).sum();
    name == local && apart < OWN_COPY_REACH * OWN_COPY_REACH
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
    sidebar_drawn: RefCell<Kept<(u64, BoardStyle, Option<Placement>)>>,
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

    fn draw_sidebar(&self, ui: &mut Ui, font: &BitmapFont, placement: Option<Placement>) {
        let style = self.style.board;
        if self.sidebar.is_obfuscated() {
            self.sidebar.draw(ui, font, style, placement);
            return;
        }
        ui.keep(
            &mut self.sidebar_drawn.borrow_mut(),
            (self.sidebar.revision(), style, placement),
            |ui| self.sidebar.draw(ui, font, style, placement),
        );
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
            self.draw_sidebar(ui, font, placement);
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
    use mako_world::scoreboard::{
        ObjectiveKind, ObjectiveMode, SLOT_SIDEBAR, TeamAction, TeamInfo,
    };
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
        assert!(name_tag_visible(board, "Me", "Ally", false));
        assert!(!name_tag_visible(board, "Me", "Foe", false));
        assert!(!name_tag_visible(board, "Me", "Shy", false));
        assert!(name_tag_visible(board, "Me", "Loud", true));
        assert!(name_tag_visible(board, "Nobody", "Foe", false));
        assert!(name_tag_visible(board, "Me", "Stranger", false));
        assert!(!name_tag_visible(board, "Me", "Stranger", true));
        assert!(name_tag_visible(board, "Nobody", "Mate", false));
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
        assert!(tags.get(&world, &font, 9).unwrap().below.is_none());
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
        let tag = tags.get(&world, &font, 9).unwrap();
        assert_eq!(chat::plain(tag.below.as_ref().unwrap()), "17 HP");
        assert!(tags.get(&world, &font, 10).is_none());
    }

    #[test]
    fn a_score_change_only_builds_the_tags_that_are_shown() {
        let mut world = world_with_teams();
        let listed = |uuid: u128| PlayerInfo {
            uuid,
            name: format!("Player{uuid}"),
            properties: Vec::new(),
            gamemode: 0,
            ping: 0,
            display_name: None,
            textures: None,
        };
        let players = (0..500).map(listed).collect();
        world.players.apply(PlayerListUpdate::Add(players));
        world.scoreboard.apply_objective(
            "hp",
            ObjectiveMode::Create {
                display_name: "HP".into(),
                kind: ObjectiveKind::Integer,
            },
        );
        world.scoreboard.set_display(SLOT_BELOW_NAME, "hp");
        let font = BitmapFont::from_atlas(&[]);
        let mut tags = NameTags::default();
        for score in [3, 4] {
            world.scoreboard.set_score("Player7", "hp", score);
            tags.sync(&world, "Player7", Some("Nick"), &font);
            assert!(tags.by_uuid.borrow().is_empty());
            let tag = tags.get(&world, &font, 7).unwrap();
            assert!(Rc::ptr_eq(&tag, &tags.get(&world, &font, 7).unwrap()));
            assert_eq!(chat::plain(&tag.name), "Nick");
            let below = chat::plain(tag.below.as_ref().unwrap());
            assert_eq!(below, format!("{score} HP"));
            assert_eq!(tags.by_uuid.borrow().len(), 1);
        }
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

    fn sidebar_world(owner: &str) -> World {
        let mut world = World::new();
        let board = &mut world.scoreboard;
        board.apply_objective(
            "side",
            ObjectiveMode::Create {
                display_name: "Title".into(),
                kind: ObjectiveKind::Integer,
            },
        );
        board.set_display(SLOT_SIDEBAR, "side");
        board.set_score(owner, "side", 3);
        world
    }

    /// Every glyph fills its cell, so all of them are equally wide.
    fn solid_font() -> BitmapFont {
        BitmapFont::from_sheet(&mako_assets::Image {
            width: 128,
            height: 128,
            rgba: vec![255; 128 * 128 * 4],
        })
    }

    type Corner = (Option<[f32; 2]>, Option<mako_render::Color>);

    fn picture(
        scale: f32,
        canvas: &mut Ui,
        draw: impl FnOnce(&mut Ui),
    ) -> (Option<[f32; 4]>, Vec<Corner>) {
        canvas.begin(1280, 720, scale);
        draw(canvas);
        let corners = (0..canvas.vertex_count())
            .map(|index| (canvas.vertex_uv(index), canvas.vertex_color(index)))
            .collect();
        (canvas.extent_since(0), corners)
    }

    #[test]
    fn the_kept_sidebar_always_looks_like_a_new_one() {
        let font = solid_font();
        let lang = Translations::default();
        let mut world = sidebar_world("Alice");
        let mut ui = ServerUi::default();
        let mut canvas = Ui::new();
        let mut seen = Vec::new();
        let mut check = |ui: &mut ServerUi, world: &World, scale: f32, placement| {
            ui.sync(world, &font, &lang, 0.016, 427.0, |_| false);
            let new = picture(scale, &mut Ui::new(), |canvas| {
                ui.sidebar.draw(canvas, &font, ui.style.board, placement);
            });
            for _ in 0..2 {
                let kept = picture(scale, &mut canvas, |canvas| {
                    ui.draw_sidebar(canvas, &font, placement);
                });
                assert_eq!(kept, new);
            }
            assert!(!seen.contains(&new), "this change is visible");
            seen.push(new);
        };
        check(&mut ui, &world, 2.0, None);
        world.scoreboard.set_score("Alice", "side", 4);
        check(&mut ui, &world, 2.0, None);
        world.scoreboard.apply_objective(
            "side",
            ObjectiveMode::Update {
                display_name: "§eOther".into(),
                kind: ObjectiveKind::Integer,
            },
        );
        check(&mut ui, &world, 2.0, None);
        for prefix in ["§c", "§9"] {
            world.scoreboard.apply_team(
                "t",
                TeamAction::Create {
                    info: TeamInfo {
                        prefix: prefix.into(),
                        ..TeamInfo::default()
                    },
                    players: vec!["Alice".into()],
                },
            );
            check(&mut ui, &world, 2.0, None);
        }
        check(&mut ui, &world, 3.0, None);
        let mut style = UiStyle::default();
        style.board.scale = 0.5;
        ui.set_style(style);
        check(&mut ui, &world, 3.0, None);
        for x in [0.2, 0.4] {
            let placement = Placement {
                x,
                y: 0.3,
                scale: 1.0,
            };
            check(&mut ui, &world, 3.0, Some(placement));
        }
        style.board.hidden = true;
        ui.set_style(style);
        check(&mut ui, &world, 3.0, None);
    }

    #[test]
    fn obfuscated_sidebar_text_changes_every_frame() {
        let font = solid_font();
        let world = sidebar_world("§kabcdefghijkl");
        let mut ui = ServerUi::default();
        ui.sync(
            &world,
            &font,
            &Translations::default(),
            0.016,
            427.0,
            |_| false,
        );
        let mut canvas = Ui::new();
        let mut frame = || {
            picture(2.0, &mut canvas, |canvas| {
                ui.draw_sidebar(canvas, &font, None);
            })
        };
        assert_ne!(frame(), frame());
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
