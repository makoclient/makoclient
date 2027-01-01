//! The server-driven part of the 1.21.11 HUD: the tab list, the scoreboard
//! sidebar, boss bars and name tags.
//!
//! Layout, colours and sorting follow vanilla 1.21.11 as the Minecraft Wiki
//! describes it (Player list, Scoreboard, Boss bar, Name tag); the sprites
//! come from the player's own 1.21.11 jar. Text is flattened and measured
//! once when a packet changes it; drawing a frame only walks cached spans.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::Instant;

use glam::{DVec3, Vec3};
use mako_assets::Image;
use mako_auth::texture_hash;
use mako_mods::{Placement, Points};
use mako_protocol::play::players::parse_textures;
use mako_protocol::v774::hud::NumberFormat;
use mako_protocol::v774::login::ProfileProperty;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::nbt::Nbt;
use mako_render::badge::{BADGE_ADVANCE, Badge};
use mako_render::entities::{NAME_TAG_SCALE, label_lift};
use mako_render::hearts::HeartColor;
use mako_render::v774::letters::WorldLetter;
use mako_render::{
    Camera, Color, EntityMesh, LabelLine, LabelStamp, LabelStyle, TextStyle, Ui, Weight, rgb, rgba,
};
use mako_world::SkinModel;
use mako_world_v774::sizes::{baby_hitbox_scale, baby_metadata_index, entity_size, is_living};
use mako_world_v774::{
    DISPLAY_SLOT_BELOW_NAME, DISPLAY_SLOT_LIST, Entity, Motions, Objective, PlayerInfo, ScoreEntry,
    Scoreboard, Team, UiState, World,
};
use rustc_hash::FxHashMap;

use crate::chat::Span;
use crate::font::{BitmapFont, Format};
use crate::heads;
use crate::health_tag;
use crate::hud_mods::element_rect;
use crate::scoreboard_ui::{columns, draw_badge_coloured, ping_color, ping_icon, ping_text};
use crate::server_ui::is_own_copy;
use crate::text::{colored_glyphs, span_lines};
use crate::tnt_timer;
use crate::ui_style::{BoardStyle, BossStyle, TabStyle};
use crate::v774_chat::{
    FlatSpan, MARK_ITALIC, MARK_OBFUSCATED, MARK_STRIKE, MARK_UNDERLINE, flatten, flatten_in,
    mask_nick, named, spans_width, wrap_spans,
};
use crate::v774_game::{default_skin_index, default_skin_model};
use crate::v774_world_letters::{Fonts, Row, WorldLetters};
use crate::widgets::Rect;

type Lang = HashMap<String, String>;

const TEXT_SIZE: f32 = 8.0;
const LINE: f32 = 9.0;
const UNDERLINE_Y: f32 = 8.0;
const STRIKE_Y: f32 = 4.0;
const WHITE: u32 = 0xffffff;
// Default number styles (Minecraft Wiki, Scoreboard: number formats).
const SIDEBAR_NUMBER: u32 = 0xff5555;
const LIST_NUMBER: u32 = 0xffff55;
const GAME_MODE_SPECTATOR: i32 = 3;
const RENDER_HEARTS: i32 = 1;
// The 16 chat colours in formatting-code order; team colours index them.
const LEGACY: [u32; 16] = [
    0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xffaa00, 0xaaaaaa, 0x555555,
    0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff,
];

const TAB_MAX_PLAYERS: usize = 80;
const TAB_TOP: f32 = 10.0;
const TAB_COLUMN_GAP: f32 = 5.0;
const TAB_SIDE_ROOM: f32 = 50.0;
const TAB_CELL_PADDING: f32 = 13.0;
const TAB_HEARTS_WIDTH: f32 = 90.0;
const TAB_BACKGROUND: f32 = 128.0 / 255.0;
const TAB_CELL_ALPHA: f32 = 32.0 / 255.0;
const SPECTATOR_ALPHA: f32 = 144.0 / 255.0;
const HEAD: f32 = 8.0;
const HEAD_ADVANCE: f32 = 9.0;
const PING_WIDTH: f32 = 10.0;
const PING_HEIGHT: f32 = 8.0;
const PING_NUMBER_WIDTH: f32 = 14.0;
const HEART: f32 = 9.0;

const SIDEBAR_MAX_ROWS: usize = 15;
const SIDEBAR_MARGIN: f32 = 3.0;
const SIDEBAR_ROW_ALPHA: f32 = 0.3;
const SIDEBAR_TITLE_ALPHA: f32 = 0.4;

const BOSS_WIDTH: f32 = 182.0;
const BOSS_HEIGHT: f32 = 5.0;
const BOSS_TOP: f32 = 12.0;
const BOSS_STEP: f32 = 19.0;
const BOSS_LERP_SECONDS: f32 = 0.1;

const NAME_TAG_RANGE: f64 = 64.0;
const SNEAKING_NAME_TAG_RANGE: f64 = 32.0;
/// The letters of a sneaking player and of a name behind a wall are half as strong (measured on
/// black: 130 of 255, `1.21.11-sneak-names`); 1.8.9 has an eighth.
const FAINT_NAME: f32 = 128.0 / 255.0;
const FUSE_LIFT: f64 = 1.3;
const META_HEALTH: u8 = 9;
const META_ABSORPTION: u8 = 17;
const BELOW_NAME_RANGE: f64 = 10.0;
const NAME_TAG_LIFT: f64 = 0.5;
// Vanilla 1.21 draws name tags at 0.025 blocks a pixel.
const TAG_SCALE: f32 = 0.025 / NAME_TAG_SCALE;
const BELOW_NAME_STEP: f32 = 9.0 * 1.15 * 0.025;
pub const PLAYER: &str = "minecraft:player";
const ARMOR_STAND: &str = "minecraft:armor_stand";
const MANNEQUIN: &str = "minecraft:mannequin";
// Entity metadata (Minecraft Wiki, Java Edition protocol: entity metadata).
const META_FLAGS: u8 = 0;
const META_CUSTOM_NAME: u8 = 2;
const META_NAME_VISIBLE: u8 = 3;
#[cfg(test)]
const META_POSE: u8 = 6;
const META_STAND_FLAGS: u8 = 15;
/// The line below a mannequin's name: a text, none, or left out for the usual "NPC".
const META_DESCRIPTION: u8 = 19;
const FLAG_CROUCHING: i8 = 0x02;
const FLAG_INVISIBLE: i8 = 0x20;
const STAND_SMALL: i8 = 0x01;
const STAND_MARKER: i8 = 0x10;
#[cfg(test)]
const POSE_CROUCHING: i32 = 5;
// Team options (Minecraft Wiki, Java Edition protocol: Update Teams).
const SEE_FRIENDLY_INVISIBLES: u8 = 0x02;
const TAGS_NEVER: i32 = 1;
const TAGS_HIDE_FOR_OTHER_TEAMS: i32 = 2;
const TAGS_HIDE_FOR_OWN_TEAM: i32 = 3;

const SPRITES: &str = "assets/minecraft/textures/gui/sprites/";
const ATLAS_ROW: u32 = 152;
const BOSS_COLUMN: u32 = 256;
/// The notch overlays need a second column: the container sheets start at atlas row 256, so one
/// column of 22 cells would run into them.
const BOSS_NOTCH_COLUMN: u32 = BOSS_COLUMN + BOSS_WIDTH as u32 + 4;
/// Sprites per column: the seven colours with background and progress.
const BOSS_COLOUR_CELLS: usize = 14;
const BOSS_COLOURS: [&str; 7] = ["pink", "blue", "red", "green", "yellow", "purple", "white"];
const BOSS_NOTCHES: [&str; 4] = ["notched_6", "notched_10", "notched_12", "notched_20"];
const PING_SPRITES: [&str; 6] = [
    "ping_5",
    "ping_4",
    "ping_3",
    "ping_2",
    "ping_1",
    "ping_unknown",
];
const HEAD_CELLS: usize = 128;
const HEADS_PER_ROW: u32 = 32;

/// The tab list, sidebar and boss bar sprites this module draws, with their
/// cells in the GUI atlas: `(path, x, y, width, height)`.
pub fn atlas_sprites() -> impl Iterator<Item = (String, u32, u32, u32, u32)> {
    let pings = PING_SPRITES.iter().enumerate().map(|(i, name)| {
        (
            format!("{SPRITES}icon/{name}.png"),
            i as u32 * (PING_WIDTH as u32 + 1),
            ATLAS_ROW,
            PING_WIDTH as u32,
            PING_HEIGHT as u32,
        )
    });
    let bars = BOSS_COLOURS
        .iter()
        .chain(&BOSS_NOTCHES)
        .flat_map(|name| ["background", "progress"].map(|part| format!("{name}_{part}")))
        .enumerate()
        .map(|(i, name)| {
            (
                format!("{SPRITES}boss_bar/{name}.png"),
                boss_cell(i).0,
                boss_cell(i).1,
                BOSS_WIDTH as u32,
                BOSS_HEIGHT as u32,
            )
        });
    pings.chain(bars)
}

fn ping_src(icon: usize) -> [f32; 4] {
    [
        icon as f32 * (PING_WIDTH + 1.0),
        ATLAS_ROW as f32,
        PING_WIDTH,
        PING_HEIGHT,
    ]
}

fn boss_cell(index: usize) -> (u32, u32) {
    let (column, row) = if index < BOSS_COLOUR_CELLS {
        (BOSS_COLUMN, index)
    } else {
        (BOSS_NOTCH_COLUMN, index - BOSS_COLOUR_CELLS)
    };
    (column, ATLAS_ROW + row as u32 * (BOSS_HEIGHT as u32 + 1))
}

/// The atlas cell of boss bar sprite `index` (colours then notch overlays,
/// background before progress).
fn boss_src(index: usize, width: f32) -> [f32; 4] {
    let (x, y) = boss_cell(index);
    [x as f32, y as f32, width, BOSS_HEIGHT]
}

fn weight(bold: bool) -> Weight {
    if bold {
        Weight::SemiBold
    } else {
        Weight::Regular
    }
}

fn faded([r, g, b, a]: Color, alpha: f32) -> Color {
    [r, g, b, a * alpha]
}

/// One span at `(x, y)`: slanted when italic, with a one pixel line under it
/// or through it. Returns the advance.
pub fn draw_span(
    ui: &mut Ui,
    x: f32,
    y: f32,
    span: &FlatSpan,
    weight: Weight,
    color: Color,
) -> f32 {
    if ui.has_mc_font() {
        return draw_shaded(ui, (x, y), span, weight, (color, None));
    }
    let italic = span.marks & MARK_ITALIC != 0;
    let advance = ui.text_slanted(x, y, &span.text, TEXT_SIZE, weight, color, italic);
    if span.marks & MARK_UNDERLINE != 0 {
        ui.rect(x, y + UNDERLINE_Y, advance, 1.0, color, 0.0);
    }
    if span.marks & MARK_STRIKE != 0 {
        ui.rect(x, y + STRIKE_Y, advance, 1.0, color, 0.0);
    }
    advance
}

fn font_style(span: &FlatSpan, weight: Weight) -> TextStyle {
    TextStyle {
        bold: weight == Weight::SemiBold,
        italic: span.marks & MARK_ITALIC != 0,
        underline: span.marks & MARK_UNDERLINE != 0,
        strike: span.marks & MARK_STRIKE != 0,
        obfuscated: span.marks & MARK_OBFUSCATED != 0,
        shadow: false,
    }
}

/// One span in the game's font, with a shadow if it has a colour for one. Returns the advance.
pub fn draw_shaded(
    ui: &mut Ui,
    at: (f32, f32),
    span: &FlatSpan,
    weight: Weight,
    colors: (Color, Option<Color>),
) -> f32 {
    let style = font_style(span, weight);
    ui.in_font(span.font(), |ui| {
        ui.mc_text_shaded(at, &span.text, TEXT_SIZE, colors, style)
    })
}

/// A span without the lines under or through it, which `draw_spans` draws after all letters.
fn draw_letters(ui: &mut Ui, at: (f32, f32), span: &FlatSpan, color: Color) -> f32 {
    let weight = weight(span.bold);
    if !ui.has_mc_font() {
        return draw_span(ui, at.0, at.1, span, weight, color);
    }
    let style = TextStyle {
        underline: false,
        strike: false,
        ..font_style(span, weight)
    };
    ui.in_font(span.font(), |ui| {
        ui.mc_text(at.0, at.1, &span.text, TEXT_SIZE, color, style)
    })
}

/// Draws spans left to right from `(x, y)`, with vanilla's drop shadow one
/// pixel down and right when `shadow` is set or a span asks for one.
pub fn draw_spans(ui: &mut Ui, (x, y): (f32, f32), spans: &[FlatSpan], alpha: f32, shadow: bool) {
    let width = |ui: &mut Ui, span| spans_width(ui, std::slice::from_ref(span));
    if shadow || spans.iter().any(|span| span.look.is_some()) {
        let mut pen = x + 1.0;
        for span in spans {
            pen += match span.shadow(shadow) {
                Some(color) => draw_letters(ui, (pen, y + 1.0), span, faded(color, alpha)),
                None => width(ui, span),
            };
        }
    }
    let mut pen = x;
    for span in spans {
        pen += draw_letters(ui, (pen, y), span, faded(rgb(span.color), alpha));
    }
    let lined = |span: &FlatSpan| span.marks & (MARK_UNDERLINE | MARK_STRIKE) != 0;
    if ui.has_mc_font() && spans.iter().any(lined) {
        let mut pen = x;
        for span in spans {
            let (width, style) = (width(ui, span), font_style(span, weight(span.bold)));
            if let Some(color) = span.shadow(shadow) {
                let color = faded(color, alpha);
                ui.mc_lines(pen + 1.0, y + 1.0, width, TEXT_SIZE, color, style);
            }
            let color = faded(rgb(span.color), alpha);
            ui.mc_lines(pen, y, width, TEXT_SIZE, color, style);
            pen += width;
        }
    }
}

fn plain(text: String, color: u32) -> FlatSpan {
    FlatSpan {
        events: None,
        text,
        color,
        bold: false,
        marks: 0,
        look: None,
    }
}

/// The colour a team's formatting number stands for.
pub fn team_rgb(color: i32) -> Option<u32> {
    usize::try_from(color)
        .ok()
        .and_then(|index| LEGACY.get(index).copied())
}

fn team_color(team: &Team) -> Option<u32> {
    team_rgb(team.color)
}

/// The hyphenated text form of a UUID: the name a server's scoreboard uses for an entity.
pub fn uuid_string(uuid: u128) -> String {
    String::from_utf8_lossy(&uuid_ascii(uuid)).into_owned()
}

fn uuid_ascii(uuid: u128) -> [u8; 36] {
    let mut text = [b'-'; 36];
    let mut shift = 128;
    for (at, byte) in text.iter_mut().enumerate() {
        if !matches!(at, 8 | 13 | 18 | 23) {
            shift -= 4;
            *byte = b"0123456789abcdef"[(uuid >> shift) as usize & 15];
        }
    }
    text
}

/// A custom name the way the owner's team shows it: prefix, the name in the team colour (its own
/// colours win), suffix.
pub fn named_with_team(
    board: &Scoreboard,
    owner: &str,
    custom: &Nbt,
    lang: &Lang,
) -> Vec<FlatSpan> {
    let Some(team) = board.team_of(owner) else {
        let mut name = flatten(custom, lang);
        mask_nick(&mut name);
        return name;
    };
    let color = team_color(team).unwrap_or(WHITE);
    let mut out = flatten_in(&team.prefix, lang, color);
    out.extend(flatten_in(custom, lang, color));
    out.extend(flatten_in(&team.suffix, lang, color));
    out.retain(|span| !span.text.is_empty());
    mask_nick(&mut out);
    out
}

/// A score owner's literal text: legacy `\u{a7}` codes in it format the text instead of showing,
/// and `\u{a7}r` goes back to `color`.
fn owner_spans(owner: &str, color: u32, lang: &Lang) -> Vec<FlatSpan> {
    flatten_in(&Nbt::String(owner.to_string()), lang, color)
}

/// `owner` the way its team shows it: prefix, name and suffix, with the team
/// colour on every part that sets no colour of its own.
pub fn team_name(board: &Scoreboard, owner: &str, lang: &Lang) -> Vec<FlatSpan> {
    let Some(team) = board.team_of(owner) else {
        let mut name = owner_spans(owner, WHITE, lang);
        mask_nick(&mut name);
        return name;
    };
    let color = team_color(team).unwrap_or(WHITE);
    let mut out = flatten_in(&team.prefix, lang, color);
    out.extend(owner_spans(owner, color, lang));
    out.extend(flatten_in(&team.suffix, lang, color));
    out.retain(|span| !span.text.is_empty());
    mask_nick(&mut out);
    out
}

/// A replacement name on the sidebar keeps its team's prefix and suffix (measured on the real
/// client: `[A] Custom name <` for a team member with a custom score name).
fn decorate_display(
    board: &Scoreboard,
    owner: &str,
    name: Vec<FlatSpan>,
    lang: &Lang,
) -> Vec<FlatSpan> {
    let mut name = name;
    mask_nick(&mut name);
    let Some(team) = board.team_of(owner) else {
        return name;
    };
    let color = team_color(team).unwrap_or(WHITE);
    let mut out = flatten_in(&team.prefix, lang, color);
    out.extend(name);
    out.extend(flatten_in(&team.suffix, lang, color));
    out.retain(|span| !span.text.is_empty());
    out
}

fn style_of(style: &Nbt) -> (u32, bool) {
    let color = style
        .get("color")
        .and_then(Nbt::as_str)
        .and_then(named)
        .unwrap_or(WHITE);
    let bold = match style.get("bold") {
        Some(Nbt::Byte(b)) => *b != 0,
        Some(Nbt::Int(i)) => *i != 0,
        Some(Nbt::String(s)) => s == "true",
        _ => false,
    };
    (color, bold)
}

/// A score as its number format shows it: the score's own format, else the
/// objective's, else plain digits in `default_color`. Blank gives no text.
pub fn score_text(
    entry: Option<&ScoreEntry>,
    objective: &Objective,
    default_color: u32,
    lang: &Lang,
) -> Vec<FlatSpan> {
    let value = entry.map_or(0, |e| e.score);
    let format = entry
        .and_then(|e| e.number_format.as_ref())
        .or(objective.number_format.as_ref());
    match format {
        Some(NumberFormat::Blank) => Vec::new(),
        Some(NumberFormat::Fixed(text)) => flatten(text, lang),
        Some(NumberFormat::Styled(style)) => {
            let (color, bold) = style_of(style);
            vec![FlatSpan {
                events: None,
                text: value.to_string(),
                color,
                bold,
                marks: 0,
                look: None,
            }]
        }
        None => vec![plain(value.to_string(), default_color)],
    }
}

fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

/// The sidebar's rows: owners starting with `#` stay hidden, the highest
/// scores come first, ties by name, at most fifteen.
pub fn sidebar_rows(objective: &Objective) -> Vec<(&str, &ScoreEntry)> {
    let mut rows: Vec<(&str, &ScoreEntry)> = objective
        .scores
        .iter()
        .filter(|(owner, _)| !owner.starts_with('#'))
        .map(|(owner, entry)| (owner.as_str(), entry))
        .collect();
    rows.sort_by(|a, b| {
        b.1.score
            .cmp(&a.1.score)
            .then_with(|| cmp_ignore_case(a.0, b.0))
    });
    rows.truncate(SIDEBAR_MAX_ROWS);
    rows
}

/// The listed players in tab list order: the server's list order (highest
/// first), spectators last, then by team name and player name.
pub fn tab_order<'a>(
    board: &Scoreboard,
    players: impl Iterator<Item = &'a PlayerInfo>,
) -> Vec<&'a PlayerInfo> {
    let mut keyed: Vec<(&PlayerInfo, &str)> = players
        .filter(|info| info.listed)
        .map(|info| {
            let team = board.team_of(&info.name).map_or("", |t| t.name.as_str());
            (info, team)
        })
        .collect();
    keyed.sort_by(|(a, team_a), (b, team_b)| {
        let spectator = |p: &PlayerInfo| p.game_mode == GAME_MODE_SPECTATOR;
        b.list_order
            .cmp(&a.list_order)
            .then_with(|| spectator(a).cmp(&spectator(b)))
            .then_with(|| team_a.cmp(team_b))
            .then_with(|| cmp_ignore_case(&a.name, &b.name))
    });
    keyed.into_iter().map(|(info, _)| info).collect()
}

fn skin_hash(properties: &[ProfileProperty]) -> Option<String> {
    let textures = properties
        .iter()
        .find(|p| p.name == "textures")
        .and_then(|p| parse_textures(&p.value))?;
    let url = textures.skin_url.as_deref()?;
    texture_hash(url).map(str::to_string)
}

fn head_origin(cell: usize) -> (u32, u32) {
    // The two default faces sit in the first two cells of the strip.
    let (x, y) = heads::default_origin(SkinModel::Classic);
    let index = cell as u32 + 2;
    let size = heads::HEAD_SIZE;
    (
        x + index % HEADS_PER_ROW * size,
        y + index / HEADS_PER_ROW * size,
    )
}

fn cell_src((x, y): (u32, u32)) -> [f32; 4] {
    [x as f32, y as f32, HEAD, HEAD]
}

/// Faces for the tab list, kept apart from the entity skin cells so a long
/// list never pushes skins out of the world.
#[derive(Debug)]
pub struct TabHeads {
    /// Which of the eighteen default skins have their face and hat in the atlas.
    defaults: [bool; 18],
    cells: FxHashMap<String, usize>,
    owners: Vec<Option<String>>,
    next: usize,
    generation: u64,
    uploads: Vec<((u32, u32), Image)>,
}

impl Default for TabHeads {
    fn default() -> Self {
        Self {
            defaults: [false; 18],
            cells: FxHashMap::default(),
            owners: vec![None; HEAD_CELLS],
            next: 0,
            generation: 0,
            uploads: Vec::new(),
        }
    }
}

impl TabHeads {
    /// Stores the default Steve and Alex faces.
    pub fn set_defaults(&mut self, steve: &Image, alex: &Image) {
        for (skin, model) in [(steve, SkinModel::Classic), (alex, SkinModel::Slim)] {
            if let Some((face, _)) = heads::face_layers(skin) {
                self.uploads.push((heads::default_origin(model), face));
            }
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// Stores the face and hat layer of default skin `index` (0 to 17).
    pub fn set_default_skin(&mut self, index: usize, skin: &Image) {
        let Some(known) = self.defaults.get_mut(index) else {
            return;
        };
        if let Some((face, hat)) = heads::face_layers(skin) {
            self.uploads
                .push((heads::default_skin_origin(index, false), face));
            self.uploads
                .push((heads::default_skin_origin(index, true), hat));
            *known = true;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Takes a loaded skin's face and hat; the oldest face makes room when
    /// every cell is used.
    pub fn accept(&mut self, hash: String, face: Image, hat: Image) {
        if self.cells.contains_key(&hash) {
            return;
        }
        let cell = self.next;
        self.next = (self.next + 1) % HEAD_CELLS;
        if let Some(old) = self.owners[cell].take() {
            self.cells.remove(&old);
        }
        self.uploads.push((head_origin(cell * 2), face));
        self.uploads.push((head_origin(cell * 2 + 1), hat));
        self.owners[cell] = Some(hash.clone());
        self.cells.insert(hash, cell);
        self.generation = self.generation.wrapping_add(1);
    }

    /// Draws a player's face, 12 across, and returns the hash of a skin still to be fetched.
    pub fn draw_large(
        &self,
        ui: &mut Ui,
        uuid: u128,
        properties: &[ProfileProperty],
        (x, y): (f32, f32),
        alpha: f32,
    ) -> bool {
        let (missing, head) = self.head(uuid, properties, true);
        let tint = [1.0, 1.0, 1.0, alpha];
        ui.sprite(x, y, 12.0, 12.0, head.face, tint);
        if let Some(hat) = head.hat {
            ui.sprite(x, y, 12.0, 12.0, hat, tint);
        }
        missing.is_some()
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, ((u32, u32), Image)> {
        self.uploads.drain(..)
    }

    fn head(
        &self,
        uuid: u128,
        properties: &[ProfileProperty],
        show_hat: bool,
    ) -> (Option<String>, Head) {
        let hash = skin_hash(properties);
        let cell = hash.as_ref().and_then(|h| self.cells.get(h)).copied();
        let head = match cell {
            Some(cell) => Head {
                face: cell_src(head_origin(cell * 2)),
                hat: show_hat.then(|| cell_src(head_origin(cell * 2 + 1))),
            },
            None => {
                let index = default_skin_index(uuid);
                if self.defaults[index] {
                    Head {
                        face: cell_src(heads::default_skin_origin(index, false)),
                        hat: show_hat.then(|| cell_src(heads::default_skin_origin(index, true))),
                    }
                } else {
                    Head {
                        face: cell_src(heads::default_origin(default_skin_model(uuid))),
                        hat: None,
                    }
                }
            }
        };
        (hash.filter(|_| cell.is_none()), head)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Head {
    face: [f32; 4],
    hat: Option<[f32; 4]>,
}

#[derive(Debug, Clone, PartialEq)]
struct TabEntry {
    uuid: u128,
    /// The player is named Dinnerbone or Grumm: its head is drawn upside down while the player is
    /// in the world with the cape layer shown (see `flipped`).
    flip_name: bool,
    flipped: bool,
    badge: Badge,
    name: Vec<FlatSpan>,
    spectator: bool,
    ping: i32,
    score: i32,
    score_text: Vec<FlatSpan>,
    score_width: f32,
    head: Head,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TabKey {
    players: u64,
    board: u64,
    banners: u64,
    heads: u64,
    badges: (u64, bool),
    faces: bool,
    width: u32,
    scale: u32,
    style: (bool, bool, bool),
}

/// What the tab list needs from the world for one rebuild.
pub struct TabSource<'a> {
    pub world: &'a World,
    pub lang: &'a Lang,
    pub heads: &'a TabHeads,
    /// The players have their faces beside their names: in an own world and on a server that
    /// encrypts. One that does not has narrower cells (854 x 480, `tab_list`: 104 pixels of the GUI
    /// against 113).
    pub faces: bool,
    /// The Mako badge beside a name, and a key that changes whenever an answer of it does.
    pub badge: &'a dyn Fn(u128) -> Badge,
    pub badges: (u64, bool),
}

#[derive(Debug, Default)]
pub struct TabList {
    key: Option<TabKey>,
    entries: Vec<TabEntry>,
    hearts: Option<bool>,
    faces: bool,
    /// The list objective's name (not its display name): it follows the number a crowded hearts row shows.
    hearts_label: String,
    max_name: f32,
    max_score: f32,
    header: Vec<(Vec<FlatSpan>, f32)>,
    footer: Vec<(Vec<FlatSpan>, f32)>,
    cols: usize,
    rows: usize,
    cell: f32,
    width: f32,
}

fn banner_lines(
    ui: &mut Ui,
    tag: Option<&Nbt>,
    lang: &Lang,
    limit: f32,
) -> Vec<(Vec<FlatSpan>, f32)> {
    let Some(tag) = tag else {
        return Vec::new();
    };
    let spans = flatten(tag, lang);
    if spans.is_empty() {
        return Vec::new();
    }
    wrap_spans(ui, &spans, limit)
        .into_iter()
        .map(|line| {
            let width = spans_width(ui, &line);
            (line, width)
        })
        .collect()
}

impl TabList {
    /// Whether the list shows while the key is held: always on a server; in
    /// singleplayer only with company or a list objective.
    pub fn shows(world: &World, singleplayer: bool) -> bool {
        !singleplayer
            || world.players.iter().filter(|p| p.listed).count() > 1
            || world
                .ui
                .scoreboard
                .display_objective(DISPLAY_SLOT_LIST)
                .is_some()
    }

    /// Rebuilds the cached layout when the players, scores, header, heads or
    /// screen changed; `request` asks for skins that have no face yet.
    pub fn sync(
        &mut self,
        ui: &mut Ui,
        source: &TabSource<'_>,
        style: TabStyle,
        request: &mut dyn FnMut(u128, &[ProfileProperty]),
    ) {
        let world = source.world;
        let (w, _) = ui.size();
        let key = TabKey {
            players: world.players.generation(),
            board: world.ui.scoreboard.generation(),
            banners: world.ui.tab_generation,
            heads: source.heads.generation,
            badges: source.badges,
            faces: source.faces,
            width: w.to_bits(),
            scale: ui.scale().to_bits(),
            style: (style.header, style.footer, style.ping_numbers),
        };
        if self.key != Some(key) {
            self.key = Some(key);
            self.rebuild(ui, source, style, request);
        }
        self.refresh_flips(world);
    }

    /// Marks the heads that are upside down: the player is loaded in the world, so the real client
    /// has its entity, which Dinnerbone and Grumm turn over.
    fn refresh_flips(&mut self, world: &World) {
        if !self.entries.iter().any(|entry| entry.flip_name) {
            return;
        }
        for entry in &mut self.entries {
            entry.flipped = entry.flip_name
                && world.entities.iter().any(|e| {
                    e.uuid == entry.uuid && crate::v774_game::upside_down(world, e, PLAYER)
                });
        }
    }

    fn rebuild(
        &mut self,
        ui: &mut Ui,
        source: &TabSource<'_>,
        style: TabStyle,
        request: &mut dyn FnMut(u128, &[ProfileProperty]),
    ) {
        let (world, lang) = (source.world, source.lang);
        let board = &world.ui.scoreboard;
        let objective = board.display_objective(DISPLAY_SLOT_LIST);
        self.hearts = objective.map(|o| o.render_type == RENDER_HEARTS);
        self.hearts_label = objective.map(|o| o.name.clone()).unwrap_or_default();
        self.faces = source.faces;
        self.entries.clear();
        self.max_name = 0.0;
        self.max_score = 0.0;
        let space = ui.text_width(" ", TEXT_SIZE, Weight::Regular);
        for info in tab_order(board, world.players.iter())
            .into_iter()
            .take(TAB_MAX_PLAYERS)
        {
            let spectator = info.game_mode == GAME_MODE_SPECTATOR;
            let mut name = match &info.display_name {
                Some(display) => flatten(display, lang),
                None => team_name(board, &info.name, lang),
            };
            mask_nick(&mut name);
            if spectator {
                for span in &mut name {
                    span.marks |= MARK_ITALIC;
                }
            }
            let badge = (source.badge)(info.uuid);
            let room = if badge.is_some() { BADGE_ADVANCE } else { 0.0 };
            self.max_name = self.max_name.max(spans_width(ui, &name) + room);
            let entry = objective.and_then(|o| o.scores.get(&info.name));
            let score_text = match objective {
                Some(o) if o.render_type != RENDER_HEARTS => {
                    score_text(entry, o, LIST_NUMBER, lang)
                }
                _ => Vec::new(),
            };
            let score_width = spans_width(ui, &score_text);
            if score_width > 0.0 {
                self.max_score = self.max_score.max(space + score_width);
            }
            let (missing, head) = source
                .heads
                .head(info.uuid, &info.properties, info.show_hat);
            if missing.is_some() {
                request(info.uuid, &info.properties);
            }
            self.entries.push(TabEntry {
                uuid: info.uuid,
                flip_name: matches!(info.name.as_str(), "Dinnerbone" | "Grumm"),
                flipped: false,
                badge,
                name,
                spectator,
                ping: info.latency,
                score: entry.map_or(0, |e| e.score),
                score_text,
                score_width,
                head,
            });
        }
        let (w, _) = ui.size();
        let w = w.ceil();
        let limit = (w - TAB_SIDE_ROOM).max(1.0);
        self.header = if style.header {
            banner_lines(ui, world.ui.tab_header.as_ref(), lang, limit)
        } else {
            Vec::new()
        };
        self.footer = if style.footer {
            banner_lines(ui, world.ui.tab_footer.as_ref(), lang, limit)
        } else {
            Vec::new()
        };
        let (cols, rows) = columns(self.entries.len());
        self.cols = cols;
        self.rows = rows;
        let value = match self.hearts {
            Some(true) => TAB_HEARTS_WIDTH,
            Some(false) => self.max_score,
            None => 0.0,
        };
        let ping = if style.ping_numbers {
            PING_NUMBER_WIDTH
        } else {
            0.0
        };
        let per_cell = self.name_left() + self.max_name + value + TAB_CELL_PADDING + ping;
        self.cell = ((cols as f32 * per_cell).min(w - TAB_SIDE_ROOM) / cols as f32).floor();
        let list = self.cell * cols as f32 + (cols - 1) as f32 * TAB_COLUMN_GAP;
        self.width = self
            .header
            .iter()
            .chain(&self.footer)
            .map(|(_, width)| *width)
            .fold(list, f32::max);
    }

    /// Where a name begins in its cell.
    fn name_left(&self) -> f32 {
        if self.faces { HEAD_ADVANCE } else { 0.0 }
    }

    fn banner(
        &self,
        ui: &mut Ui,
        lines: &[(Vec<FlatSpan>, f32)],
        y: &mut f32,
        center: f32,
        alpha: f32,
    ) {
        if lines.is_empty() {
            return;
        }
        let half = (self.width / 2.0).floor();
        ui.rect(
            center - half - 1.0,
            *y - 1.0,
            half * 2.0 + 2.0,
            lines.len() as f32 * LINE + 1.0,
            rgba(0, alpha),
            0.0,
        );
        for (line, width) in lines {
            let x = center - (width / 2.0).floor();
            draw_spans(ui, (x, *y), line, 1.0, true);
            *y += LINE;
        }
        *y += 1.0;
    }

    pub fn draw(&self, ui: &mut Ui, style: TabStyle) {
        let base = ui.scale();
        let scale = style.scale.clamp(0.5, 2.0);
        if scale != 1.0 {
            ui.set_scale(base * scale);
        }
        self.draw_at(ui, style);
        ui.set_scale(base);
    }

    fn draw_at(&self, ui: &mut Ui, style: TabStyle) {
        let (w, _) = ui.size();
        let center = (w.ceil() / 2.0).floor();
        let background = (TAB_BACKGROUND * style.background).min(1.0);
        let mut y = TAB_TOP;
        self.banner(ui, &self.header, &mut y, center, background);
        let half = (self.width / 2.0).floor();
        ui.rect(
            center - half - 1.0,
            y - 1.0,
            half * 2.0 + 2.0,
            self.rows as f32 * LINE + 1.0,
            rgba(0, background),
            0.0,
        );
        let list = self.cell * self.cols as f32 + (self.cols.max(1) - 1) as f32 * TAB_COLUMN_GAP;
        let left = center - (list / 2.0).floor();
        let [container, full, half_heart] = crate::v774_hud::heart_sprites();
        let gold = crate::v774_hud::absorbing_heart_sprites();
        for slot in 0..self.cols * self.rows {
            let (col, row) = (slot / self.rows, slot % self.rows);
            let x = left + col as f32 * (self.cell + TAB_COLUMN_GAP);
            let cy = y + row as f32 * LINE;
            ui.rect(x, cy, self.cell, HEAD, rgba(WHITE, TAB_CELL_ALPHA), 0.0);
            let Some(entry) = self.entries.get(slot) else {
                continue;
            };
            let alpha = if entry.spectator {
                SPECTATOR_ALPHA
            } else {
                1.0
            };
            // The real client draws a spectator's head at full strength; only the name is dimmed.
            let tint = [1.0; 4];
            let turned = |src: [f32; 4]| {
                if entry.flipped {
                    [src[0], src[1] + src[3], src[2], -src[3]]
                } else {
                    src
                }
            };
            if self.faces {
                ui.sprite(x, cy, HEAD, HEAD, turned(entry.head.face), tint);
                if let Some(hat) = entry.head.hat {
                    ui.sprite(x, cy, HEAD, HEAD, turned(hat), tint);
                }
            }
            let tx = x + self.name_left();
            let name_x = if entry.badge.is_some() {
                let owner = entry.badge == Badge::Owner;
                draw_badge_coloured(ui, (tx, cy), 1.0, alpha, owner);
                tx + BADGE_ADVANCE
            } else {
                tx
            };
            draw_spans(ui, (name_x, cy), &entry.name, alpha, true);
            if let Some(hearts) = self.hearts
                && !entry.spectator
            {
                let x1 = tx + self.max_name + 1.0;
                let x2 = x1
                    + if hearts {
                        TAB_HEARTS_WIDTH
                    } else {
                        self.max_score
                    };
                if x2 - x1 > 5.0 {
                    if hearts {
                        draw_hearts(
                            ui,
                            entry.score,
                            (x1, x2),
                            cy,
                            [container, full, half_heart],
                            gold,
                            &self.hearts_label,
                        );
                    } else {
                        draw_spans(
                            ui,
                            (x2 - entry.score_width, cy),
                            &entry.score_text,
                            1.0,
                            true,
                        );
                    }
                }
            }
            if style.ping_numbers {
                let text = ping_text(entry.ping);
                let width = ui.text_width(&text, TEXT_SIZE, Weight::Regular);
                let color = rgb(ping_color(entry.ping));
                ui.text(
                    x + self.cell - 1.0 - width,
                    cy,
                    &text,
                    TEXT_SIZE,
                    Weight::Regular,
                    color,
                );
                continue;
            }
            let icon = ping_icon(entry.ping) as usize;
            ui.sprite(
                x + self.cell - PING_WIDTH - 1.0,
                cy,
                PING_WIDTH,
                PING_HEIGHT,
                ping_src(icon),
                rgb(WHITE),
            );
        }
        y += self.rows as f32 * LINE + 1.0;
        self.banner(ui, &self.footer, &mut y, center, background);
    }
}

/// How many heart containers a hearts score shows and how many pixels apart they sit in a column
/// `width` wide: 8 px for up to ten hearts (a 90 px column), then `(width - 4) / (score / 2)`
/// rounded down.
fn hearts_layout(score: i32, width: f32) -> (i32, f32) {
    let containers = ((score + 1) / 2).max(10);
    let spread = (score / 2).max(10);
    (
        containers,
        ((width - 4.0) / spread as f32).floor().min(HEART),
    )
}

/// What a crowded hearts row shows instead of hearts: the half-point count as a decimal and the
/// objective's name (`22.0hp`).
fn hearts_text(score: i32, label: &str) -> String {
    format!("{:?}{label}", score as f32 / 2.0)
}

/// A hearts score in the tab list: ten red hearts for the first 20 points, gold ones for the rest,
/// 8 px apart while there are at most ten containers and closer together beyond that (stride
/// `(width - 4) / max(10, score / 2)`, rounded down; measured on the real 1.21.11 client, scores
/// 1 to 30). A score of 0 or less draws nothing, and a stride of 3 or less shows the number (`22.0hp`, pure green, centred).
fn draw_hearts(
    ui: &mut Ui,
    score: i32,
    (x1, x2): (f32, f32),
    y: f32,
    sprites: [[f32; 4]; 3],
    gold: [[f32; 4]; 2],
    label: &str,
) {
    if score <= 0 {
        return;
    }
    let [container, full, half] = sprites;
    let (containers, step) = hearts_layout(score, x2 - x1);
    if step > 3.0 {
        for index in 0..containers {
            let hx = x1 + index as f32 * step;
            ui.sprite(hx, y, HEART, HEART, container, rgb(WHITE));
            // Hearts 11 and up show the points above 20.
            let (points, full, half) = if index < 10 {
                (score.min(20), full, half)
            } else {
                (score - 20, gold[0], gold[1])
            };
            let local = if index < 10 { index } else { index - 10 };
            if local * 2 + 1 < points {
                ui.sprite(hx, y, HEART, HEART, full, rgb(WHITE));
            } else if local * 2 + 1 == points {
                ui.sprite(hx, y, HEART, HEART, half, rgb(WHITE));
            }
        }
    } else {
        // Measured on the real client: the half-point count as a decimal (`22.0`) and the
        // objective's name (the id: `hp` still shows after a display name `Life` is set), pure green, centred in the column.
        let text = hearts_text(score, label);
        let width = ui.text_width(&text, TEXT_SIZE, Weight::Regular);
        ui.text(
            ((x1 + x2 - width) / 2.0).floor(),
            y,
            &text,
            TEXT_SIZE,
            Weight::Regular,
            rgb(0x00ff00),
        );
    }
}

#[derive(Debug, Clone, PartialEq)]
struct SidebarLine {
    name: Vec<FlatSpan>,
    name_width: f32,
    score: Vec<FlatSpan>,
    score_width: f32,
}

#[derive(Debug, Default)]
pub struct Sidebar {
    key: Option<(u64, u32)>,
    title: Vec<FlatSpan>,
    title_width: f32,
    lines: Vec<SidebarLine>,
    width: f32,
    plain_width: f32,
}

impl Sidebar {
    pub fn sync(&mut self, ui: &mut Ui, board: &Scoreboard, local: &str, lang: &Lang) {
        let key = (board.generation(), ui.scale().to_bits());
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        self.lines.clear();
        self.title.clear();
        let Some(objective) = board.sidebar_for(local) else {
            return;
        };
        self.title = flatten(&objective.display_name, lang);
        self.title_width = spans_width(ui, &self.title);
        let spacer = ui.text_width(": ", TEXT_SIZE, Weight::Regular);
        self.width = self.title_width;
        self.plain_width = self.title_width;
        for (owner, entry) in sidebar_rows(objective) {
            let name = match &entry.display {
                Some(display) => decorate_display(board, owner, flatten(display, lang), lang),
                None => team_name(board, owner, lang),
            };
            let name_width = spans_width(ui, &name);
            let score = score_text(Some(entry), objective, SIDEBAR_NUMBER, lang);
            let score_width = spans_width(ui, &score);
            let gap = if score_width > 0.0 { spacer } else { 0.0 };
            self.width = self.width.max(name_width + gap + score_width);
            self.plain_width = self.plain_width.max(name_width);
            self.lines.push(SidebarLine {
                name,
                name_width,
                score,
                score_width,
            });
        }
    }

    fn shown(&self, style: BoardStyle) -> bool {
        self.key.is_some() && !style.hidden && (!self.lines.is_empty() || !self.title.is_empty())
    }

    fn row_width(&self, style: BoardStyle) -> f32 {
        if style.numbers {
            self.width
        } else {
            self.plain_width
        }
    }

    /// Where the sidebar is drawn and at what scale, on a screen of `screen` GUI pixels.
    pub fn rect(
        &self,
        screen: (f32, f32),
        style: BoardStyle,
        placement: Option<Placement>,
    ) -> Option<(Rect, f32)> {
        if !self.shown(style) {
            return None;
        }
        let rows = self.lines.len() as f32 * LINE;
        let size = (self.row_width(style) + 4.0, rows + LINE + 1.0);
        if let Some(placement) = placement {
            return Some((element_rect(placement, size, screen), placement.scale));
        }
        let scale = style.scale.clamp(0.5, 2.0);
        let (left, bottom) = self.origin((screen.0 / scale, screen.1 / scale), style);
        let rect = Rect {
            x: (left - 2.0) * scale,
            y: (bottom - rows - LINE - 1.0) * scale,
            w: size.0 * scale,
            h: size.1 * scale,
        };
        Some((rect, scale))
    }

    /// The left edge of the names and the bottom of the last row, at vanilla's place.
    fn origin(&self, (w, h): (f32, f32), style: BoardStyle) -> (f32, f32) {
        let (w, h) = (w.ceil(), h.ceil());
        let rows = self.lines.len() as f32 * LINE;
        let bottom = (h / 2.0).floor() + (rows / 3.0).floor() + (h * style.offset).round();
        let left = if style.left {
            SIDEBAR_MARGIN + 2.0
        } else {
            w - self.row_width(style) - SIDEBAR_MARGIN
        };
        (left, bottom)
    }

    /// `placement` is where the player moved the sidebar to; `None` keeps vanilla's place.
    pub fn draw(&self, ui: &mut Ui, style: BoardStyle, placement: Option<Placement>) {
        if !self.shown(style) {
            return;
        }
        let base = ui.scale();
        let moved = placement.and_then(|placement| self.rect(ui.size(), style, Some(placement)));
        let scale = moved.map_or(style.scale.clamp(0.5, 2.0), |(_, scale)| scale);
        if scale != 1.0 {
            ui.set_scale(base * scale);
        }
        let origin = match moved {
            Some((rect, _)) => (
                rect.x / scale + 2.0,
                rect.y / scale + self.lines.len() as f32 * LINE + LINE + 1.0,
            ),
            None => self.origin(ui.size(), style),
        };
        self.draw_at(ui, style, origin);
        ui.set_scale(base);
    }

    fn draw_at(&self, ui: &mut Ui, style: BoardStyle, (left, bottom): (f32, f32)) {
        let width = self.row_width(style);
        let rows = self.lines.len() as f32 * LINE;
        let right = left + width + 2.0;
        let top = bottom - rows;
        let alpha = |a: f32| rgba(0, (a * style.background).min(1.0));
        ui.rect(
            left - 2.0,
            top - LINE - 1.0,
            right - left + 2.0,
            LINE,
            alpha(SIDEBAR_TITLE_ALPHA),
            0.0,
        );
        ui.rect(
            left - 2.0,
            top - 1.0,
            right - left + 2.0,
            rows + 1.0,
            alpha(SIDEBAR_ROW_ALPHA),
            0.0,
        );
        let title_x = left + (width / 2.0).floor() - (self.title_width / 2.0).floor();
        draw_spans(ui, (title_x, top - LINE), &self.title, 1.0, style.shadow);
        for (index, line) in self.lines.iter().enumerate() {
            let y = top + index as f32 * LINE;
            draw_spans(ui, (left, y), &line.name, 1.0, style.shadow);
            if style.numbers {
                draw_spans(
                    ui,
                    (right - line.score_width, y),
                    &line.score,
                    1.0,
                    style.shadow,
                );
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ShownBar {
    uuid: u128,
    title: Vec<FlatSpan>,
    title_width: f32,
    color: usize,
    notches: Option<usize>,
    from: f32,
    to: f32,
    changed: Instant,
}

impl ShownBar {
    fn progress(&self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.changed).as_secs_f32() / BOSS_LERP_SECONDS)
            .clamp(0.0, 1.0);
        (self.from + (self.to - self.from) * t).clamp(0.0, 1.0)
    }
}

/// The filled part of a bar in pixels: any health above zero shows at least one.
fn boss_fill(health: f32) -> f32 {
    if health > 0.0 {
        (health * (BOSS_WIDTH - 1.0)).floor() + 1.0
    } else {
        0.0
    }
}

/// Boss bars in the order the server added them, easing toward a new health
/// over a tenth of a second like vanilla's.
#[derive(Debug, Default)]
pub struct BossBars {
    key: Option<(u64, u32)>,
    bars: Vec<ShownBar>,
}

impl BossBars {
    pub fn sync(&mut self, ui: &mut Ui, state: &UiState, lang: &Lang, now: Instant) {
        let key = (state.boss_generation, ui.scale().to_bits());
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let old = std::mem::take(&mut self.bars);
        for bar in &state.boss_bars {
            let title = flatten(&bar.title, lang);
            let title_width = spans_width(ui, &title);
            let health = bar.health.clamp(0.0, 1.0);
            let (from, changed) = match old.iter().find(|b| b.uuid == bar.uuid) {
                Some(shown) if shown.to != health => (shown.progress(now), now),
                Some(shown) => (shown.from, shown.changed),
                None => (health, now),
            };
            self.bars.push(ShownBar {
                uuid: bar.uuid,
                title,
                title_width,
                color: usize::try_from(bar.color)
                    .ok()
                    .filter(|c| *c < BOSS_COLOURS.len())
                    .unwrap_or(0),
                notches: usize::try_from(bar.dividers)
                    .ok()
                    .and_then(|d| d.checked_sub(1))
                    .filter(|n| *n < BOSS_NOTCHES.len()),
                from,
                to: health,
                changed,
            });
        }
    }

    /// The bars' bounds from their vanilla top centre, for `rows` of screen height.
    fn bounds(&self, style: BossStyle, screen_height: f32) -> Rect {
        let mut width = BOSS_WIDTH;
        let mut shown = 0;
        let mut y = BOSS_TOP + style.offset;
        for bar in &self.bars {
            if style.name {
                width = width.max(bar.title_width);
            }
            shown += 1;
            y += BOSS_STEP;
            if y >= screen_height / 3.0 {
                break;
            }
        }
        let title = if style.name { LINE } else { 0.0 };
        Rect {
            x: -(width / 2.0).floor(),
            y: -title,
            w: width,
            h: (shown.max(1) - 1) as f32 * BOSS_STEP + BOSS_HEIGHT + title,
        }
    }

    /// Where the bars are drawn and at what scale, on a screen of `screen` GUI pixels.
    pub fn rect(
        &self,
        screen: (f32, f32),
        style: BossStyle,
        placement: Option<Placement>,
    ) -> Option<(Rect, f32)> {
        if self.bars.is_empty() || style.hidden {
            return None;
        }
        let scale = placement.map_or(style.scale.clamp(0.5, 2.0), |p| p.scale);
        let bounds = self.bounds(style, screen.1 / scale);
        if let Some(placement) = placement {
            return Some((element_rect(placement, (bounds.w, bounds.h), screen), scale));
        }
        let center = ((screen.0 / scale).ceil() / 2.0).floor();
        let rect = Rect {
            x: (center + bounds.x) * scale,
            y: (BOSS_TOP + style.offset + bounds.y) * scale,
            w: bounds.w * scale,
            h: bounds.h * scale,
        };
        Some((rect, scale))
    }

    /// `placement` is where the player moved the bars to; `None` keeps vanilla's place.
    pub fn draw(&self, ui: &mut Ui, now: Instant, style: BossStyle, placement: Option<Placement>) {
        if self.bars.is_empty() || style.hidden {
            return;
        }
        let base = ui.scale();
        let moved = placement.and_then(|placement| self.rect(ui.size(), style, Some(placement)));
        let scale = moved.map_or(style.scale.clamp(0.5, 2.0), |(_, scale)| scale);
        if scale != 1.0 {
            ui.set_scale(base * scale);
        }
        let (w, h) = ui.size();
        let (center, top) = match moved {
            Some((rect, _)) => {
                let bounds = self.bounds(style, h);
                (rect.x / scale - bounds.x, rect.y / scale - bounds.y)
            }
            None => ((w.ceil() / 2.0).floor(), BOSS_TOP + style.offset),
        };
        let x = center - (BOSS_WIDTH / 2.0).floor();
        let mut y = top;
        for bar in &self.bars {
            let fill = boss_fill(bar.progress(now));
            let colour = bar.color * 2;
            let notch = bar.notches.map(|n| (BOSS_COLOURS.len() + n) * 2);
            ui.sprite(
                x,
                y,
                BOSS_WIDTH,
                BOSS_HEIGHT,
                boss_src(colour, BOSS_WIDTH),
                rgb(WHITE),
            );
            if let Some(notch) = notch {
                ui.sprite(
                    x,
                    y,
                    BOSS_WIDTH,
                    BOSS_HEIGHT,
                    boss_src(notch, BOSS_WIDTH),
                    rgb(WHITE),
                );
            }
            if fill > 0.0 {
                ui.sprite(
                    x,
                    y,
                    fill,
                    BOSS_HEIGHT,
                    boss_src(colour + 1, fill),
                    rgb(WHITE),
                );
                if let Some(notch) = notch {
                    ui.sprite(
                        x,
                        y,
                        fill,
                        BOSS_HEIGHT,
                        boss_src(notch + 1, fill),
                        rgb(WHITE),
                    );
                }
            }
            if style.name {
                let tx = center - (bar.title_width / 2.0).floor();
                draw_spans(ui, (tx, y - LINE), &bar.title, 1.0, true);
            }
            y += BOSS_STEP;
            if y - top + BOSS_TOP + style.offset >= (h / 3.0).floor() {
                break;
            }
        }
        ui.set_scale(base);
    }
}

#[derive(Debug, Clone, PartialEq)]
enum TagKey {
    Player {
        uuid: u128,
        board: u64,
        players: u64,
    },
    Named {
        board: u64,
        name: Nbt,
        below: Description<Nbt>,
    },
}

/// What stands below the name of a mannequin.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Description<T> {
    None,
    Usual,
    Text(T),
}

impl<'a> Description<&'a Nbt> {
    fn of(kind: &str, entity: &'a Entity) -> Self {
        match entity.metadata.get(&META_DESCRIPTION) {
            _ if kind != MANNEQUIN => Self::None,
            Some(EntityDataValue::OptionalComponent(Some(text))) => Self::Text(text),
            Some(EntityDataValue::OptionalComponent(None)) => Self::None,
            _ => Self::Usual,
        }
    }

    fn is(self, kept: &Description<Nbt>) -> bool {
        match (self, kept) {
            (Self::Text(text), Description::Text(kept)) => text == kept,
            (Self::None, Description::None) | (Self::Usual, Description::Usual) => true,
            _ => false,
        }
    }

    fn line(self, lang: &Lang) -> Option<Vec<FlatSpan>> {
        let usual;
        let text = match self {
            Self::None => return None,
            Self::Text(text) => text,
            Self::Usual => {
                let label = Nbt::String("entity.minecraft.mannequin.label".into());
                usual = Nbt::Compound(vec![("translate".into(), label)]);
                &usual
            }
        };
        Some(flatten(text, lang))
    }
}

#[derive(Debug)]
struct Tag {
    key: TagKey,
    name: Placed,
    below: Option<Placed>,
    seen: u64,
}

/// A row and, once it has been drawn, its quads with the looks they were made for.
#[derive(Debug)]
struct Placed {
    row: Row,
    looks: Option<(bool, Badge, LabelStyle)>,
    stamp: LabelStamp,
}

impl From<Row> for Placed {
    fn from(row: Row) -> Self {
        Self {
            row,
            looks: None,
            stamp: LabelStamp::default(),
        }
    }
}

impl Placed {
    /// Draws the row, laying its quads out only when it looks different from the last time.
    fn draw(
        &mut self,
        (mesh, scratch): (&mut EntityMesh, &mut EntityMesh),
        anchor: Vec3,
        axes: (Vec3, Vec3),
        marks: (bool, Badge),
        style: LabelStyle,
    ) {
        if mesh.takes_stamps() {
            let looks = (marks.0, marks.1, style);
            if self.looks != Some(looks) {
                let row = &self.row;
                let kept = self.stamp.record(scratch, |scratch, anchor, axes| {
                    draw_row(scratch, anchor, axes, row, marks, style);
                });
                self.looks = kept.then_some(looks);
            }
            if self.looks.is_some() && mesh.stamp_label(&self.stamp, anchor, axes) {
                return;
            }
        }
        draw_row(mesh, anchor, axes, &self.row, marks, style);
    }
}

fn visible_custom_name(entity: &Entity) -> Option<&Nbt> {
    let visible = matches!(
        entity.metadata.get(&META_NAME_VISIBLE),
        Some(EntityDataValue::Boolean(true))
    );
    match entity.metadata.get(&META_CUSTOM_NAME) {
        Some(EntityDataValue::OptionalComponent(Some(name))) if visible => Some(name),
        _ => None,
    }
}

fn meta_byte(entity: &Entity, index: u8) -> i8 {
    match entity.metadata.get(&index) {
        Some(EntityDataValue::Byte(b)) => *b,
        _ => 0,
    }
}

/// The height of an entity's box, where its name tag sits half a block above
/// (Minecraft Wiki entity pages).
pub fn entity_height(kind: &str, entity: &Entity) -> f64 {
    match kind {
        PLAYER | MANNEQUIN => {
            f64::from(mako_physics_v774::pose::remote_dimensions(entity, 1.0).height)
        }
        ARMOR_STAND => {
            let flags = meta_byte(entity, META_STAND_FLAGS);
            if flags & STAND_MARKER != 0 {
                0.0
            } else if flags & STAND_SMALL != 0 {
                0.9875
            } else {
                1.975
            }
        }
        _ => {
            let height = entity_size(kind).map_or(1.8, |size| {
                (f64::from(size.height) * 1000.0).round() / 1000.0
            });
            let baby = baby_metadata_index(kind).is_some_and(|index| {
                matches!(
                    entity.metadata.get(&index),
                    Some(EntityDataValue::Boolean(true))
                )
            });
            if baby {
                height * f64::from(baby_hitbox_scale(kind))
            } else {
                height * f64::from(mako_physics_v774::grown_factor(kind, entity))
            }
        }
    }
}

/// Whether the team rules let the local player see `target`'s name tag.
pub fn tag_allowed(board: &Scoreboard, local: &str, target: &str) -> bool {
    let Some(theirs) = board.team_of(target) else {
        return true;
    };
    let mine = board.team_of(local);
    let same = mine.is_some_and(|m| m.name == theirs.name);
    match theirs.name_tag_visibility {
        TAGS_NEVER => false,
        TAGS_HIDE_FOR_OTHER_TEAMS => mine.is_none() || same,
        TAGS_HIDE_FOR_OWN_TEAM => mine.is_none() || !same,
        _ => true,
    }
}

pub fn sees_invisible(board: &Scoreboard, local: &str, target: &str) -> bool {
    match (board.team_of(local), board.team_of(target)) {
        (Some(mine), Some(theirs)) => {
            mine.name == theirs.name && theirs.flags & SEE_FRIENDLY_INVISIBLES != 0
        }
        _ => false,
    }
}

/// What the name tags read each frame.
pub struct TagScene<'a> {
    pub world: &'a World,
    pub motions: &'a Motions,
    pub camera: &'a Camera,
    /// The widest vertical field of view the frame may be drawn with, in radians.
    pub fov_y: f32,
    pub aspect: f32,
    pub local_id: i32,
    pub local_name: &'a str,
    pub lang: &'a Lang,
    pub style: LabelStyle,
    /// The id of the scale attribute, which sizes a player's box (and so the tag's height).
    pub scale_attribute: Option<i32>,
    /// From which distance on an entity of this type is not drawn, and its name neither.
    pub reach: &'a dyn Fn(&Entity, &str) -> f64,
    /// The renderer's light curve: tag text is lit like the entity it belongs to.
    pub lighting: mako_render::Lighting,
    pub badge: &'a dyn Fn(u128) -> Badge,
    pub own: Option<OwnTag>,
    pub player_health: Option<health_tag::Style>,
    pub mob_health: Option<health_tag::Style>,
}

#[derive(Debug, Clone, Copy)]
pub struct OwnTag {
    pub uuid: u128,
    pub feet: [f64; 3],
    pub height: f32,
    pub sneaking: bool,
    /// What a hat adds on top of the head.
    pub hat_rise: f32,
}

fn vitals(world: &World, entity: &Entity, kind: &str) -> Option<health_tag::Vitals> {
    let float = |index: u8| match entity.metadata.get(&index) {
        Some(EntityDataValue::Float(value)) if value.is_finite() => Some(*value),
        _ => None,
    };
    let health = float(META_HEALTH).filter(|health| *health > 0.0)?;
    let max_health = world
        .registries
        .id("minecraft:attribute", "minecraft:max_health")
        .and_then(|id| entity.attributes.get(&(id as i32)))
        .map(|value| mako_physics_v774::attribute_value("max_health", value) as f32);
    let absorption = if kind == PLAYER {
        float(META_ABSORPTION).unwrap_or(0.0)
    } else {
        0.0
    };
    Some(health_tag::Vitals {
        health,
        max_health,
        absorption,
        color: HeartColor::Normal,
    })
}

/// The health of a player as the server reported it, for the trade indicator: only while its name
/// tag may be seen from `eye`, like the health indicator.
pub fn seen_health(world: &World, local: &str, eye: DVec3, id: i32) -> Option<Points> {
    let entity = world.entities.get(id)?;
    let info = world.players.get(entity.uuid)?;
    let flags = meta_byte(entity, META_FLAGS);
    let range = if flags & FLAG_CROUCHING != 0 {
        SNEAKING_NAME_TAG_RANGE
    } else {
        NAME_TAG_RANGE
    };
    let place = DVec3::from_array(world.place_of(entity));
    if world.entity_name(id) != Some(PLAYER)
        || info.game_mode == GAME_MODE_SPECTATOR
        || flags & FLAG_INVISIBLE != 0
        || place.distance_squared(eye) >= range * range
        || !tag_allowed(&world.ui.scoreboard, local, &info.name)
    {
        return None;
    }
    vitals(world, entity, PLAYER).map(|vitals| Points {
        health: vitals.health,
        absorption: vitals.absorption,
    })
}

/// The block light on a name in view. A standing player's never has less than 2: at night it shows
/// as (88, 80, 125), a sneaking one's as the place is lit (`1.21.11-sneak-names`).
fn name_glow(block: u8, sneaking: bool) -> u8 {
    if sneaking { block } else { block.max(2) }
}

/// How far outside the corners of the screen a label is still built, in radians: for a view that
/// damage or nausea moves, and a field of view that changes after the tags are made.
const VIEW_SLACK: f32 = 0.25;

/// A cone around everything the camera can see.
#[derive(Debug, Clone, Copy)]
struct ViewCone {
    forward: Vec3,
    sin: f32,
    cos: f32,
}

impl ViewCone {
    fn new(forward: Vec3, fov_y: f32, aspect: f32) -> Self {
        let corner = ((fov_y * 0.5).tan() * aspect.hypot(1.0)).atan();
        let (sin, cos) = (corner + VIEW_SLACK).min(1.55).sin_cos();
        Self { forward, sin, cos }
    }

    /// Whether a ball of `radius` at `from_eye` is wholly outside.
    fn misses(self, from_eye: Vec3, radius: f32) -> bool {
        let depth = from_eye.dot(self.forward);
        let aside = (from_eye.length_squared() - depth * depth).max(0.0).sqrt();
        aside * self.cos - depth * self.sin > radius
    }
}

/// Name tags above players and named mobs, drawn with the jar's
/// `font/ascii.png` and [`WorldLetters`] through the shared label pass:
/// see-through when the entity stands, faint and hidden behind blocks when
/// it sneaks.
#[derive(Debug)]
pub struct NameTags {
    font: BitmapFont,
    /// The round of the letters the tags belong to, and whether they have shadows.
    laid_out: (u64, bool),
    tags: FxHashMap<i32, Tag>,
    own: Option<(TagKey, Placed)>,
    /// Where rows are laid out before their quads are kept.
    scratch: EntityMesh,
    frame: u64,
    /// How many entities that are no players had their team looked up.
    #[cfg(test)]
    teams_asked: usize,
}

impl Default for NameTags {
    fn default() -> Self {
        Self {
            font: BitmapFont::from_atlas(&[]),
            laid_out: (0, false),
            tags: FxHashMap::default(),
            own: None,
            scratch: EntityMesh::with_box_instances(),
            frame: 0,
            #[cfg(test)]
            teams_asked: 0,
        }
    }
}

impl NameTags {
    pub fn set_font(&mut self, sheet: &Image) {
        self.font = BitmapFont::from_sheet(sheet);
        self.tags.clear();
        self.own = None;
    }

    fn row(&self, letters: &mut WorldLetters, line: &[FlatSpan]) -> Row {
        let mut fonts = Fonts {
            sheet: &self.font,
            letters,
        };
        fonts.row(line, self.laid_out.1)
    }

    fn below_line(
        &self,
        letters: &mut WorldLetters,
        board: &Scoreboard,
        name: &str,
        lang: &Lang,
    ) -> Option<Row> {
        let objective = board.display_objective(DISPLAY_SLOT_BELOW_NAME)?;
        let mut flat = score_text(objective.scores.get(name), objective, WHITE, lang);
        flat.push(plain(" ".to_string(), WHITE));
        flat.extend(flatten(&objective.display_name, lang));
        Some(self.row(letters, &flat))
    }

    /// Makes sure the cached tag for `entity` is current; `false` when it
    /// shows no name.
    fn refresh(
        &mut self,
        scene: &TagScene<'_>,
        letters: &mut WorldLetters,
        entity: &Entity,
        kind: &str,
    ) -> bool {
        let world = scene.world;
        let board = &world.ui.scoreboard;
        let frame = self.frame;
        if kind == PLAYER {
            let Some(info) = world.players.get(entity.uuid) else {
                return false;
            };
            let key = TagKey::Player {
                uuid: entity.uuid,
                board: board.tag_generation(),
                players: world.players.name_generation(),
            };
            let fresh = self.tags.get(&entity.id).is_some_and(|t| t.key == key);
            if !fresh {
                let name = self.row(letters, &team_name(board, &info.name, scene.lang));
                let below = self.below_line(letters, board, &info.name, scene.lang);
                self.tags.insert(
                    entity.id,
                    Tag {
                        key,
                        name: name.into(),
                        below: below.map(Placed::from),
                        seen: frame,
                    },
                );
            }
        } else {
            let Some(custom) = visible_custom_name(entity) else {
                return false;
            };
            let board_generation = board.tag_generation();
            let described = Description::of(kind, entity);
            let fresh = self.tags.get(&entity.id).is_some_and(|t| {
                matches!(&t.key, TagKey::Named { board: b, name, below }
                    if *b == board_generation && name == custom && described.is(below))
            });
            if !fresh {
                let owner = uuid_string(entity.uuid);
                let name = named_with_team(board, &owner, custom, scene.lang);
                let name = self.row(letters, &name);
                let below = described.line(scene.lang);
                let below = below.map(|line| self.row(letters, &line));
                self.tags.insert(
                    entity.id,
                    Tag {
                        key: TagKey::Named {
                            board: board_generation,
                            name: custom.clone(),
                            below: match described {
                                Description::None => Description::None,
                                Description::Usual => Description::Usual,
                                Description::Text(text) => Description::Text(text.clone()),
                            },
                        },
                        name: name.into(),
                        below: below.map(Placed::from),
                        seen: frame,
                    },
                );
            }
        }
        match self.tags.get_mut(&entity.id) {
            Some(tag) => {
                tag.seen = frame;
                true
            }
            None => false,
        }
    }

    /// Fills `mesh` with this frame's name tags. The mesh is cleared first:
    /// on the 1.21.11 path it only carries labels.
    pub fn fill(
        &mut self,
        scene: &TagScene<'_>,
        letters: &mut WorldLetters,
        mesh: &mut EntityMesh,
    ) {
        mesh.clear();
        mesh.set_heart_icons(crate::v774_hud::label_heart_icons());
        self.frame = self.frame.wrapping_add(1);
        let laid_out = (letters.round(), scene.style.shadow);
        if self.laid_out != laid_out {
            self.laid_out = laid_out;
            self.tags.clear();
            self.own = None;
        }
        let world = scene.world;
        let camera = scene.camera;
        let eye = camera.eye();
        // Tag anchors below are relative to the render origin (f64 maths).
        mesh.set_origin(camera.render_origin());
        let origin = camera.render_origin().as_dvec3();
        let forward = camera.forward();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let view = ViewCone::new(forward, scene.fov_y, scene.aspect);
        let board = &world.ui.scoreboard;
        let style = LabelStyle {
            scale: scene.style.scale * TAG_SCALE,
            modern_box: true,
            faint: FAINT_NAME,
            fog_behind_walls: false,
            // The rows have them.
            shadow: false,
            ..scene.style
        };
        let mut shown = 0usize;
        let local_spectator = world
            .players
            .iter()
            .any(|p| p.name == scene.local_name && p.game_mode == GAME_MODE_SPECTATOR);
        let mut own_shown = false;
        for entity in world.entities.iter() {
            if entity.id == scene.local_id || !entity.passengers.is_empty() {
                continue;
            }
            let Some(kind) = world.entity_name(entity.id) else {
                continue;
            };
            let flags = meta_byte(entity, META_FLAGS);
            let invisible = flags & FLAG_INVISIBLE != 0;
            let sneaking = flags & FLAG_CROUCHING != 0;
            if kind == PLAYER {
                let Some(info) = world.players.get(entity.uuid) else {
                    continue;
                };
                // A spectator is not drawn for players of other modes, name tag included.
                if info.game_mode == GAME_MODE_SPECTATOR && !local_spectator
                    || !tag_allowed(board, scene.local_name, &info.name)
                    || (invisible
                        && !local_spectator
                        && !sees_invisible(board, scene.local_name, &info.name))
                {
                    continue;
                }
            }
            let health_style = match kind {
                PLAYER => scene.player_health,
                ARMOR_STAND => None,
                _ => scene.mob_health.filter(|_| is_living(kind)),
            }
            .filter(|_| !invisible);
            // Most of a world's entities can have no tag at all.
            if kind != PLAYER && health_style.is_none() && visible_custom_name(entity).is_none() {
                continue;
            }
            let place = world.place_of(entity);
            let feet = scene
                .motions
                .sample(entity.id)
                .filter(|_| place == entity.position)
                .map_or(place, |pose| pose.position);
            let feet = DVec3::from_array(feet);
            let range = if sneaking {
                SNEAKING_NAME_TAG_RANGE
            } else {
                NAME_TAG_RANGE
            };
            let distance = feet.distance_squared(eye);
            if distance >= range * range {
                continue;
            }
            let reach = (scene.reach)(entity, kind);
            // A passenger's own place is where it got on.
            let told = if place == entity.position {
                scene.motions.server_place(entity)
            } else {
                place
            };
            if DVec3::from_array(told).distance_squared(eye) >= reach * reach {
                continue;
            }
            let person = matches!(kind, PLAYER | MANNEQUIN);
            // The height of its box, which grows with the scale attribute.
            let scale = scene
                .scale_attribute
                .and_then(|id| entity.attributes.get(&id))
                .map_or(1.0, |scale| {
                    mako_physics_v774::attribute_value("scale", scale)
                });
            let height = entity_height(kind, entity) * scale;
            // A crouching player is drawn an eighth of a block lower, and its tag moves with it
            // (measured: the real tag sits 9 px, 0.125 blocks at 5 blocks, below ours without it).
            // A mannequin crouches by its pose alone, and its tag stays bright.
            let crouches = sneaking
                || mako_physics_v774::pose::remote_pose(entity)
                    == mako_physics_v774::Pose::Crouching;
            let crouch_drop = if person && crouches { 0.125 } else { 0.0 };
            let anchor = feet + DVec3::Y * (height + NAME_TAG_LIFT - crouch_drop) - origin;
            let health = health_style.zip(vitals(world, entity, kind));
            let named = self.refresh(scene, letters, entity, kind);
            if !named && health.is_none() {
                continue;
            }
            // Asked only for what would have a tag: most of a world's entities have no name.
            // Armour stands show a visible custom name whatever the team's name tag rule says.
            if !matches!(kind, PLAYER | ARMOR_STAND) {
                #[cfg(test)]
                {
                    self.teams_asked += 1;
                }
                let member = uuid_ascii(entity.uuid);
                let member = std::str::from_utf8(&member).unwrap_or_default();
                if (invisible
                    && !local_spectator
                    && !sees_invisible(board, scene.local_name, member))
                    || !tag_allowed(board, scene.local_name, member)
                {
                    continue;
                }
            }
            if named
                && kind == PLAYER
                && let Some(own) = scene.own
                && let Some(info) = world.players.get(entity.uuid)
            {
                own_shown |= is_own_copy(scene.local_name, &info.name, feet.to_array(), own.feet);
            }
            // A row is in the camera's plane, half of it to either side of the anchor. Hearts can
            // stack far above it.
            let off_screen = health.is_none()
                && self.tags.get(&entity.id).is_some_and(|tag| {
                    let below = tag.below.as_ref().map_or(0.0, |below| below.row.width);
                    let half = tag.name.row.width.max(below) * 0.5 + BADGE_ADVANCE + 6.0;
                    let radius = half * NAME_TAG_SCALE * style.scale + 1.0;
                    view.misses((anchor - (eye - origin)).as_vec3(), radius)
                });
            if off_screen {
                shown += 1;
                continue;
            }
            let light = {
                let cell = |v: f64, lift: f64| (v + lift).floor() as i32;
                let (x, y, z) = (cell(feet.x, 0.0), cell(feet.y, 1.0), cell(feet.z, 0.0));
                let sky = world.sky_light(x, y, z).unwrap_or(15);
                let block = world.block_light(x, y, z).unwrap_or(0);
                scene.lighting.light(sky, name_glow(block, sneaking))
            };
            let style = LabelStyle { light, ..style };
            let mut line = anchor.as_vec3() - up * label_lift(sneaking, style);
            if let Some((health_style, vitals)) = health {
                let rise = health_tag::HealthTag {
                    vitals,
                    style: health_style,
                }
                .draw_world(mesh, &self.font, line, (right, up), sneaking);
                line += Vec3::Y * (BELOW_NAME_STEP * scene.style.scale + rise);
            }
            if !named {
                continue;
            }
            let Some(tag) = self.tags.get_mut(&entity.id) else {
                continue;
            };
            shown += 1;
            let badge = if kind == PLAYER {
                (scene.badge)(entity.uuid)
            } else {
                Badge::None
            };
            if let Some(below) = &mut tag.below
                && distance < BELOW_NAME_RANGE * BELOW_NAME_RANGE
            {
                below.draw(
                    (mesh, &mut self.scratch),
                    line,
                    (right, up),
                    (sneaking, Badge::None),
                    style,
                );
                line += Vec3::Y * BELOW_NAME_STEP * scene.style.scale;
            }
            tag.name.draw(
                (mesh, &mut self.scratch),
                line,
                (right, up),
                (sneaking, badge),
                style,
            );
        }
        if let Some(own) = scene.own.filter(|_| !own_shown) {
            self.fill_own(scene, own, (letters, mesh), (right, up), style);
        }
        if self.tags.len() > shown * 2 + 64 {
            let frame = self.frame;
            self.tags.retain(|_, tag| tag.seen == frame);
        }
    }
}

impl NameTags {
    /// The TNT Countdown mod: the seconds left above each primed TNT.
    pub fn label_fuses(
        &self,
        mesh: &mut EntityMesh,
        camera: &Camera,
        fuses: impl Iterator<Item = ([f64; 3], f32)>,
    ) {
        let origin = camera.render_origin().as_dvec3();
        let forward = camera.forward();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let mut text = String::new();
        for (feet, left) in fuses {
            let feet = DVec3::from_array(feet);
            if feet.distance_squared(camera.eye()) >= NAME_TAG_RANGE * NAME_TAG_RANGE {
                continue;
            }
            let color = tnt_timer::label(left.ceil() as i32, &mut text);
            let spans = [Span {
                text: std::mem::take(&mut text),
                color: rgb(color),
                format: Format::default(),
            }];
            mesh.label_decorated(
                (feet + DVec3::Y * FUSE_LIFT - origin).as_vec3(),
                right,
                up,
                self.font.width(&spans[0].text),
                (
                    colored_glyphs(&self.font, &spans),
                    span_lines(&self.font, &spans),
                ),
                false,
            );
            let [span] = spans;
            text = span.text;
        }
    }

    fn fill_own(
        &mut self,
        scene: &TagScene<'_>,
        own: OwnTag,
        (letters, mesh): (&mut WorldLetters, &mut EntityMesh),
        (right, up): (Vec3, Vec3),
        style: LabelStyle,
    ) {
        let world = scene.world;
        let key = TagKey::Player {
            uuid: own.uuid,
            board: world.ui.scoreboard.tag_generation(),
            players: world.players.name_generation(),
        };
        if self.own.as_ref().is_none_or(|(cached, ..)| *cached != key) {
            let name = team_name(&world.ui.scoreboard, scene.local_name, scene.lang);
            self.own = Some((key, self.row(letters, &name).into()));
        }
        let Some((_, name)) = &mut self.own else {
            return;
        };
        let feet = DVec3::from_array(own.feet);
        let drop = if own.sneaking { 0.125 } else { 0.0 };
        let origin = scene.camera.render_origin().as_dvec3();
        let top = f64::from(own.height) + f64::from(own.hat_rise);
        let anchor = feet + DVec3::Y * (top + NAME_TAG_LIFT - drop) - origin;
        let cell = |v: f64, lift: f64| (v + lift).floor() as i32;
        let (x, y, z) = (cell(feet.x, 0.0), cell(feet.y, 1.0), cell(feet.z, 0.0));
        let light = scene.lighting.light(
            world.sky_light(x, y, z).unwrap_or(15),
            name_glow(world.block_light(x, y, z).unwrap_or(0), own.sneaking),
        );
        let style = LabelStyle { light, ..style };
        let anchor = anchor.as_vec3() - up * label_lift(own.sneaking, style);
        let marks = (own.sneaking, (scene.badge)(own.uuid));
        name.draw((mesh, &mut self.scratch), anchor, (right, up), marks, style);
    }
}

/// One line above a head: its box, the shadows of its letters and the letters.
fn draw_row(
    mesh: &mut EntityMesh,
    anchor: Vec3,
    axes: (Vec3, Vec3),
    row: &Row,
    (sneaking, badge): (bool, Badge),
    mut style: LabelStyle,
) {
    if let Some(shadow) = &row.shadow {
        // Room for the badge, which comes with the letters: twice it would be too strong behind walls.
        let room = if badge.is_some() { BADGE_ADVANCE } else { 0.0 };
        let (letters, strokes) = shadow.content();
        let content = (
            letters.map(move |letter| WorldLetter {
                x: letter.x + room,
                ..letter
            }),
            strokes.map(move |line| LabelLine {
                from: line.from + room,
                to: line.to + room,
                ..line
            }),
        );
        let marks = (sneaking, Badge::None);
        let under = LabelStyle {
            only_shadow: true,
            ..style
        };
        mesh.label_styled(anchor, axes, row.width + room, content, marks, under);
        style.background = false;
    }
    let marks = (sneaking, badge);
    mesh.label_styled(anchor, axes, row.width, row.content(), marks, style);
}

/// Everything above, owned by the 1.21.11 game loop.
#[derive(Debug, Default)]
pub struct ServerHud {
    pub tab: TabList,
    pub heads: TabHeads,
    pub sidebar: Sidebar,
    pub bosses: BossBars,
    pub tags: NameTags,
    pub tab_held: bool,
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::hud::clientbound::{
        BossBarAction, BossEvent, ObjectiveAction, SetDisplayObjective, SetObjective,
        SetPlayerTeam, SetScore, TabList as TabListPacket, TeamAction, TeamParameters,
    };
    use mako_world_v774::{DISPLAY_SLOT_SIDEBAR, Dimension};

    use super::*;

    fn text(s: &str) -> Nbt {
        Nbt::String(s.into())
    }

    fn lang() -> Lang {
        Lang::new()
    }

    fn plain_text(spans: &[FlatSpan]) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    fn objective(
        board: &mut Scoreboard,
        name: &str,
        render_type: i32,
        format: Option<NumberFormat>,
    ) {
        board.apply_objective(&SetObjective {
            name: name.into(),
            action: ObjectiveAction::Create {
                display_name: text(name),
                render_type,
                number_format: format,
            },
        });
    }

    fn score(board: &mut Scoreboard, objective: &str, owner: &str, value: i32) {
        board.apply_score(&SetScore {
            owner: owner.into(),
            objective: objective.into(),
            score: value,
            display: None,
            number_format: None,
        });
    }

    fn team(board: &mut Scoreboard, name: &str, color: i32, visibility: i32, players: &[&str]) {
        board.apply_team(&SetPlayerTeam {
            name: name.into(),
            action: TeamAction::Create {
                parameters: Box::new(TeamParameters {
                    display_name: text(name),
                    flags: 0,
                    name_tag_visibility: visibility,
                    collision_rule: 0,
                    color,
                    prefix: text("["),
                    suffix: Nbt::Compound(vec![
                        ("text".into(), text("]")),
                        ("color".into(), text("gold")),
                    ]),
                }),
                players: players.iter().map(|p| (*p).to_string()).collect(),
            },
        });
    }

    fn info(uuid: u128, name: &str, game_mode: i32, order: i32) -> PlayerInfo {
        PlayerInfo {
            uuid,
            name: name.into(),
            properties: Vec::new(),
            game_mode,
            listed: true,
            latency: 10,
            display_name: None,
            list_order: order,
            show_hat: true,
        }
    }

    #[test]
    fn health_is_seen_only_with_the_name_tag_and_when_the_server_sends_it() {
        use mako_protocol::v774::entities::clientbound::SpawnEntity;
        let mut world = world();
        let types = [PLAYER.into(), "minecraft:pig".into()];
        world.registries.set_names("minecraft:entity_type", &types);
        for (id, kind) in [(1, 0), (2, 1)] {
            world.entities.spawn(&SpawnEntity {
                entity_id: id,
                uuid: id as u128,
                kind,
                position: [40.0, 64.0, 0.0],
                velocity: Default::default(),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
        }
        let seen = |world: &World, id| {
            seen_health(world, "Steve", DVec3::new(0.0, 65.0, 0.0), id)
                .map(|points| (points.health, points.absorption))
        };
        let set = |world: &mut World, id, index, value| {
            let entity = world.entities.get_mut(id).unwrap();
            entity.metadata.insert(index, value);
        };
        assert_eq!(seen(&world, 1), None, "nothing sent");
        for id in [1, 2] {
            set(&mut world, id, META_HEALTH, EntityDataValue::Float(15.5));
        }
        assert_eq!(seen(&world, 1), Some((15.5, 0.0)));
        assert_eq!(seen(&world, 2), None, "a pig");
        set(&mut world, 1, META_ABSORPTION, EntityDataValue::Float(4.0));
        assert_eq!(seen(&world, 1), Some((15.5, 4.0)));
        for flags in [FLAG_CROUCHING, FLAG_INVISIBLE] {
            set(&mut world, 1, META_FLAGS, EntityDataValue::Byte(flags));
            assert_eq!(seen(&world, 1), None, "{flags:#x}");
        }
        set(&mut world, 1, META_FLAGS, EntityDataValue::Byte(0));
        assert!(seen(&world, 1).is_some());
        for health in [0.0, f32::NAN] {
            set(&mut world, 1, META_HEALTH, EntityDataValue::Float(health));
            assert_eq!(seen(&world, 1), None);
        }
        set(&mut world, 1, META_HEALTH, EntityDataValue::Float(20.0));
        team(&mut world.ui.scoreboard, "red", 12, TAGS_NEVER, &["p01"]);
        assert_eq!(seen(&world, 1), None, "the team hides the name");
    }

    #[test]
    fn only_a_standing_players_name_glows_in_the_dark() {
        let glow = |sneaking| [0, 1, 2, 7].map(|block| name_glow(block, sneaking));
        assert_eq!(glow(false), [2, 2, 2, 7]);
        assert_eq!(glow(true), [0, 1, 2, 7]);
    }

    #[test]
    fn team_names_carry_the_team_colour_into_plain_parts() {
        let mut board = Scoreboard::default();
        team(&mut board, "red", 12, 0, &["Steve"]);
        let spans = team_name(&board, "Steve", &lang());
        assert_eq!(plain_text(&spans), "[Steve]");
        assert_eq!(spans[0].color, 0xff5555);
        assert_eq!(spans.last().unwrap().color, 0xffaa00);
        let alone = team_name(&board, "Alex", &lang());
        assert_eq!(plain_text(&alone), "Alex");
        assert_eq!(alone[0].color, WHITE);
    }

    #[test]
    fn legacy_codes_in_a_score_owner_format_instead_of_showing() {
        let mut board = Scoreboard::default();
        let owner = "\u{a7}0\u{a7}1\u{a7}r";
        team(&mut board, "red", 12, 0, &[owner]);
        let spans = team_name(&board, owner, &lang());
        assert_eq!(plain_text(&spans), "[]");
        let alone = team_name(&board, "\u{a7}aGo\u{a7}r!", &lang());
        assert_eq!(plain_text(&alone), "Go!");
        assert_eq!(alone[0].color, 0x55ff55);
        assert_eq!(alone[1].color, WHITE);
    }

    #[test]
    fn named_mobs_take_their_team_prefix_colour_and_suffix() {
        let uuid = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdefu128;
        assert_eq!(uuid_string(uuid), "01234567-89ab-cdef-0123-456789abcdef");
        let owner = uuid_string(uuid);
        let mut board = Scoreboard::default();
        team(&mut board, "red", 12, 0, &[owner.as_str()]);
        let spans = named_with_team(&board, &owner, &text("Zed"), &lang());
        assert_eq!(plain_text(&spans), "[Zed]");
        assert_eq!(spans[1].color, 0xff5555);
        let alone = named_with_team(&board, "other", &text("Zed"), &lang());
        assert_eq!(plain_text(&alone), "Zed");
        assert_eq!(alone[0].color, WHITE);
    }

    #[test]
    fn mob_name_tags_sit_at_the_hitbox_top_and_baby_scale() {
        let mut entity = Entity {
            id: 1,
            uuid: 1,
            kind: 0,
            position: [0.0; 3],
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
            on_ground: true,
            data: 0,
            passengers: Vec::new(),
            leash_holder: None,
            attributes: FxHashMap::default(),
            effects: FxHashMap::default(),
            metadata: FxHashMap::default(),
            equipment: FxHashMap::default(),
            teleports: 0,
            places: 0,
            turns: 0,
            seatings: 0,
            seated_on_ground: false,
            moves: 0,
            motions: 0,
            power: None,
        };
        assert!((entity_height("minecraft:husk", &entity) - 1.95).abs() < 1e-6);
        assert!((entity_height("minecraft:pig", &entity) - 0.9).abs() < 1e-6);
        entity.metadata.insert(16, EntityDataValue::Boolean(true));
        assert!((entity_height("minecraft:husk", &entity) - 0.975).abs() < 1e-6);
    }

    #[test]
    fn a_mannequin_is_an_npc_unless_the_server_says_otherwise() {
        use mako_protocol::v774::entities::clientbound::SpawnEntity;
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.entities.spawn(&SpawnEntity {
            entity_id: 1,
            uuid: 1,
            kind: 0,
            position: [0.0; 3],
            velocity: Default::default(),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        let entity = world.entities.get_mut(1).unwrap();
        assert_eq!(Description::of(MANNEQUIN, entity), Description::Usual);
        assert_eq!(Description::of("minecraft:husk", entity), Description::None);
        let shop = Nbt::String("Shop".into());
        for (sent, shown) in [(None, None), (Some(shop), Some("Shop"))] {
            let sent = EntityDataValue::OptionalComponent(sent.map(Box::new));
            entity.metadata.insert(META_DESCRIPTION, sent);
            let line = Description::of(MANNEQUIN, entity).line(&lang());
            let text: Option<String> = line.map(|line| line.iter().map(|s| &*s.text).collect());
            assert_eq!(text.as_deref(), shown);
        }
    }

    #[test]
    fn a_custom_sidebar_name_keeps_the_team_prefix_and_suffix() {
        let mut board = Scoreboard::default();
        team(&mut board, "red", 12, 0, &["Steve"]);
        let spans = decorate_display(
            &board,
            "Steve",
            vec![plain("Custom".into(), WHITE)],
            &lang(),
        );
        assert_eq!(plain_text(&spans), "[Custom]");
        let alone = decorate_display(&board, "Alex", vec![plain("Custom".into(), WHITE)], &lang());
        assert_eq!(plain_text(&alone), "Custom");
    }

    #[test]
    fn number_formats_pick_score_then_objective_then_default() {
        let mut board = Scoreboard::default();
        objective(&mut board, "plain", 0, None);
        objective(&mut board, "blank", 0, Some(NumberFormat::Blank));
        let styled = Nbt::Compound(vec![
            ("color".into(), text("aqua")),
            ("bold".into(), Nbt::Byte(1)),
        ]);
        objective(&mut board, "styled", 0, Some(NumberFormat::Styled(styled)));
        let plain_objective = board.objective("plain").unwrap();
        let entry = ScoreEntry {
            score: 7,
            display: None,
            number_format: None,
        };
        let default = score_text(Some(&entry), plain_objective, SIDEBAR_NUMBER, &lang());
        assert_eq!(default, vec![plain("7".into(), SIDEBAR_NUMBER)]);
        assert!(score_text(Some(&entry), board.objective("blank").unwrap(), 0, &lang()).is_empty());
        let shown = score_text(Some(&entry), board.objective("styled").unwrap(), 0, &lang());
        assert_eq!(
            shown,
            vec![FlatSpan {
                events: None,
                text: "7".into(),
                color: 0x55ffff,
                bold: true,
                marks: 0,
                look: None,
            }]
        );
        let fixed = ScoreEntry {
            score: 7,
            display: None,
            number_format: Some(NumberFormat::Fixed(text("seven"))),
        };
        let own = score_text(Some(&fixed), board.objective("blank").unwrap(), 0, &lang());
        assert_eq!(plain_text(&own), "seven");
        assert_eq!(
            plain_text(&score_text(None, plain_objective, 0, &lang())),
            "0"
        );
    }

    #[test]
    fn sidebar_rows_sort_by_score_then_name_and_hide_hash_owners() {
        let mut board = Scoreboard::default();
        objective(&mut board, "side", 0, None);
        for (owner, value) in [("bob", 3), ("Amy", 3), ("#hidden", 99), ("zed", 9)] {
            score(&mut board, "side", owner, value);
        }
        for extra in 0..20 {
            score(&mut board, "side", &format!("p{extra:02}"), -1);
        }
        let rows = sidebar_rows(board.objective("side").unwrap());
        let owners: Vec<&str> = rows.iter().map(|(o, _)| *o).collect();
        assert_eq!(&owners[..3], ["zed", "Amy", "bob"]);
        assert_eq!(rows.len(), SIDEBAR_MAX_ROWS);
        assert!(!owners.contains(&"#hidden"));
    }

    #[test]
    fn hearts_columns_follow_the_measured_real_spacing() {
        // Real 1.21.11 frames (`1.21.11-shots-players/20_tab_scores`, hearts objective): the stride in
        // pixels of the hearts and how many containers each score draws.
        for (score, containers, step) in [
            (1, 10, 8.0),
            (19, 10, 8.0),
            (20, 10, 8.0),
            (21, 11, 8.0),
            (22, 11, 7.0),
            (25, 13, 7.0),
            (30, 15, 5.0),
        ] {
            assert_eq!(
                hearts_layout(score, TAB_HEARTS_WIDTH),
                (containers, step),
                "score {score}"
            );
        }
    }

    #[test]
    fn a_crowded_hearts_row_shows_the_decimal_and_the_objective_name() {
        // Real 1.21.11 frames (`20_tab_scores`, step e): 44, 50 and 64 points read 22.0hp, 25.0hp
        // and 32.0hp, and 40 points (stride 4) still draws hearts.
        assert_eq!(hearts_text(44, "hp"), "22.0hp");
        assert_eq!(hearts_text(50, "kills"), "25.0kills");
        assert_eq!(hearts_text(101, ""), "50.5");
        assert_eq!(hearts_layout(40, TAB_HEARTS_WIDTH).1, 4.0);
        assert_eq!(hearts_layout(44, TAB_HEARTS_WIDTH).1, 3.0);
    }

    #[test]
    fn tab_order_uses_list_order_spectators_teams_and_names() {
        let mut board = Scoreboard::default();
        team(&mut board, "b-team", 21, 0, &["Zed"]);
        team(&mut board, "a-team", 21, 0, &["Yan"]);
        let mut hidden = info(9, "Ghost", 0, 0);
        hidden.listed = false;
        let players = [
            info(1, "amy", 0, 0),
            info(2, "Zed", 0, 0),
            info(3, "Yan", 0, 0),
            info(4, "Bob", 3, 0),
            info(5, "Cat", 1, 0),
            info(6, "Boss", 3, 5),
            hidden,
        ];
        let names: Vec<&str> = tab_order(&board, players.iter())
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["Boss", "amy", "Cat", "Yan", "Zed", "Bob"]);
    }

    #[test]
    fn name_tag_rules_follow_team_visibility() {
        let mut board = Scoreboard::default();
        team(&mut board, "never", 0, TAGS_NEVER, &["N"]);
        team(
            &mut board,
            "others",
            0,
            TAGS_HIDE_FOR_OTHER_TEAMS,
            &["O", "Me"],
        );
        team(&mut board, "own", 0, TAGS_HIDE_FOR_OWN_TEAM, &["W"]);
        assert!(!tag_allowed(&board, "Me", "N"));
        assert!(tag_allowed(&board, "Me", "O"));
        assert!(tag_allowed(&board, "Me", "W"));
        assert!(tag_allowed(&board, "Me", "Free"));
        assert!(!tag_allowed(&board, "W", "O"));
        assert!(!tag_allowed(&board, "W", "W"));
        assert!(tag_allowed(&board, "Loner", "W"));
    }

    #[test]
    fn only_entities_with_a_name_in_reach_ask_for_their_team() {
        use mako_protocol::v774::entities::clientbound::SpawnEntity;
        let mut world = World::new(Dimension::OVERWORLD);
        world
            .registries
            .set_names("minecraft:entity_type", &["minecraft:husk".into()]);
        for id in 0..500 {
            world.entities.spawn(&SpawnEntity {
                entity_id: id,
                uuid: id as u128,
                kind: 0,
                position: [f64::from(id % 20), 64.0, 3.0],
                velocity: Default::default(),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
        }
        let name = |world: &mut World, id: i32| {
            let entity = world.entities.get_mut(id).unwrap();
            let name = EntityDataValue::OptionalComponent(Some(Box::new(text("Shop"))));
            entity.metadata.insert(META_CUSTOM_NAME, name);
            entity
                .metadata
                .insert(META_NAME_VISIBLE, EntityDataValue::Boolean(true));
        };
        let mut tags = NameTags::default();
        let mut letters = WorldLetters::default();
        let mut yaw = std::f32::consts::PI;
        let mut fill = |world: &World, yaw: f32| {
            let before = tags.teams_asked;
            let mut mesh = EntityMesh::default();
            tags.fill(
                &TagScene {
                    world,
                    motions: &Motions::default(),
                    camera: &Camera::new(Vec3::new(0.0, 65.0, 0.0), yaw, 0.0),
                    fov_y: 70f32.to_radians(),
                    aspect: 16.0 / 9.0,
                    local_id: -1,
                    local_name: "Me",
                    lang: &lang(),
                    style: LabelStyle::default(),
                    scale_attribute: None,
                    reach: &|_, _| 64.0,
                    lighting: mako_render::Lighting::FULL,
                    badge: &|_| Badge::None,
                    own: None,
                    player_health: None,
                    mob_health: None,
                },
                &mut letters,
                &mut mesh,
            );
            (tags.teams_asked - before, mesh.quad_count())
        };
        assert_eq!(fill(&world, yaw), (0, 0));
        // One is named here, and another one far away.
        name(&mut world, 3);
        name(&mut world, 4);
        world.entities.get_mut(4).unwrap().position[0] = 100.0;
        let (asked, quads) = fill(&world, yaw);
        assert_eq!(asked, 1);
        assert!(quads > 0);
        // Behind the camera it has nothing to draw.
        yaw = 0.0;
        assert_eq!(fill(&world, yaw), (1, 0));
        yaw = std::f32::consts::PI;
        // The rules of the teams still count.
        let owner = uuid_string(3);
        team(
            &mut world.ui.scoreboard,
            "never",
            0,
            TAGS_NEVER,
            &[owner.as_str()],
        );
        assert_eq!(fill(&world, yaw), (1, 0));
    }

    #[test]
    fn only_labels_surely_off_screen_miss_the_view() {
        let view = ViewCone::new(Vec3::Z, 70f32.to_radians(), 16.0 / 9.0);
        assert!(view.misses(Vec3::new(0.0, 0.0, -5.0), 1.0));
        assert!(view.misses(Vec3::new(30.0, 0.0, 5.0), 1.0));
        assert!(!view.misses(Vec3::new(30.0, 0.0, 5.0), 40.0));
        assert!(!view.misses(Vec3::new(0.0, 0.0, 5.0), 1.0));
        assert!(!view.misses(Vec3::new(0.0, 0.0, -0.5), 1.0));
        // The corner of the screen.
        let top = 35f32.to_radians().tan();
        assert!(!view.misses(Vec3::new(top * 16.0 / 9.0, top, 1.0) * 40.0, 0.0));
    }

    #[test]
    fn a_kept_row_is_placed_like_a_fresh_one() {
        let sheet = BitmapFont::from_atlas(&[]);
        let mut letters = WorldLetters::default();
        let row = Fonts {
            sheet: &sheet,
            letters: &mut letters,
        }
        .row(&[plain("Shop".to_string(), WHITE)], true);
        let mut placed = Placed::from(row);
        let mut scratch = EntityMesh::with_box_instances();
        let style = LabelStyle {
            scale: 1.5,
            ..LabelStyle::default()
        };
        let axes = (Vec3::new(0.6, 0.0, 0.8), Vec3::Y);
        for (anchor, sneaking) in [(Vec3::new(1.0, 2.0, 3.0), false), (Vec3::NEG_ONE, true)] {
            let mut fresh = EntityMesh::with_box_instances();
            draw_row(
                &mut fresh,
                anchor,
                axes,
                &placed.row,
                (sneaking, Badge::Mako),
                style,
            );
            for _ in 0..2 {
                let mut kept = EntityMesh::with_box_instances();
                placed.draw(
                    (&mut kept, &mut scratch),
                    anchor,
                    axes,
                    (sneaking, Badge::Mako),
                    style,
                );
                assert!(placed.looks.is_some());
                assert!(fresh.quad_count() > 0);
                assert_eq!(kept.quad_count(), fresh.quad_count());
            }
        }
    }

    #[test]
    fn a_uuid_is_written_in_its_five_groups() {
        assert_eq!(
            uuid_string(0x0123_4567_89ab_cdef_0011_2233_4455_6677),
            "01234567-89ab-cdef-0011-223344556677"
        );
    }

    #[test]
    fn a_player_number_taken_by_another_player_gets_its_name() {
        use mako_protocol::v774::entities::clientbound::{
            PlayerInfoEntry, PlayerInfoUpdate, SpawnEntity,
        };
        let mut world = World::new(Dimension::OVERWORLD);
        world
            .registries
            .set_names("minecraft:entity_type", &[PLAYER.into()]);
        world.players.apply_update(&PlayerInfoUpdate {
            actions: 0x01,
            entries: [(1, "a"), (2, "a_longer_name")]
                .into_iter()
                .map(|(uuid, name)| PlayerInfoEntry {
                    uuid,
                    name: Some(name.into()),
                    ..Default::default()
                })
                .collect(),
        });
        let mut tags = NameTags::default();
        let mut letters = WorldLetters::default();
        let mut fill = |world: &mut World, uuid: u128| {
            world.entities.spawn(&SpawnEntity {
                entity_id: 7,
                uuid,
                kind: 0,
                position: [0.0, 64.0, 3.0],
                velocity: Default::default(),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
            let mut mesh = EntityMesh::default();
            tags.fill(
                &TagScene {
                    world,
                    motions: &Motions::default(),
                    camera: &Camera::new(Vec3::new(0.0, 65.0, 0.0), std::f32::consts::PI, 0.0),
                    fov_y: 70f32.to_radians(),
                    aspect: 16.0 / 9.0,
                    local_id: -1,
                    local_name: "Me",
                    lang: &lang(),
                    style: LabelStyle::default(),
                    scale_attribute: None,
                    reach: &|_, _| 64.0,
                    lighting: mako_render::Lighting::FULL,
                    badge: &|_| Badge::None,
                    own: None,
                    player_health: None,
                    mob_health: None,
                },
                &mut letters,
                &mut mesh,
            );
            mesh.quad_count()
        };
        let short = fill(&mut world, 1);
        assert!(fill(&mut world, 2) > short);
    }

    #[test]
    fn a_server_copy_of_the_player_leaves_only_one_name() {
        use mako_protocol::v774::entities::clientbound::{
            PlayerInfoEntry, PlayerInfoUpdate, SpawnEntity,
        };
        let mut world = World::new(Dimension::OVERWORLD);
        world
            .registries
            .set_names("minecraft:entity_type", &[PLAYER.into()]);
        world.players.apply_update(&PlayerInfoUpdate {
            actions: 0x01,
            entries: vec![PlayerInfoEntry {
                uuid: 2,
                name: Some("Me".into()),
                ..Default::default()
            }],
        });
        world.entities.spawn(&SpawnEntity {
            entity_id: 7,
            uuid: 2,
            kind: 0,
            position: [0.0, 64.0, 3.0],
            velocity: Default::default(),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        let mut tags = NameTags::default();
        let mut letters = WorldLetters::default();
        let mut fill = |own: Option<[f64; 3]>| {
            let mut mesh = EntityMesh::default();
            tags.fill(
                &TagScene {
                    world: &world,
                    motions: &Motions::default(),
                    camera: &Camera::new(Vec3::new(0.0, 65.0, 0.0), std::f32::consts::PI, 0.0),
                    fov_y: 70f32.to_radians(),
                    aspect: 16.0 / 9.0,
                    local_id: -1,
                    local_name: "Me",
                    lang: &lang(),
                    style: LabelStyle::default(),
                    scale_attribute: None,
                    reach: &|_, _| 64.0,
                    lighting: mako_render::Lighting::FULL,
                    badge: &|_| Badge::None,
                    own: own.map(|feet| OwnTag {
                        uuid: 1,
                        feet,
                        height: 1.8,
                        sneaking: false,
                        hat_rise: 0.0,
                    }),
                    player_health: None,
                    mob_health: None,
                },
                &mut letters,
                &mut mesh,
            );
            mesh.quad_count()
        };
        let copy = fill(None);
        assert_eq!(fill(Some([0.0, 64.0, 3.0])), copy);
        assert!(fill(Some([0.0, 64.0, 40.0])) > copy);
    }

    #[test]
    fn heights_follow_pose_and_armor_stand_flags() {
        let mut entity = Entity {
            id: 1,
            uuid: 1,
            kind: 0,
            position: [0.0; 3],
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
            on_ground: true,
            data: 0,
            passengers: Vec::new(),
            leash_holder: None,
            attributes: FxHashMap::default(),
            effects: FxHashMap::default(),
            metadata: FxHashMap::default(),
            equipment: FxHashMap::default(),
            teleports: 0,
            places: 0,
            turns: 0,
            seatings: 0,
            seated_on_ground: false,
            moves: 0,
            motions: 0,
            power: None,
        };
        assert!((entity_height(PLAYER, &entity) - 1.8).abs() < 1e-6);
        entity
            .metadata
            .insert(META_POSE, EntityDataValue::Pose(POSE_CROUCHING));
        assert!((entity_height(PLAYER, &entity) - 1.5).abs() < 1e-6);
        assert_eq!(entity_height(ARMOR_STAND, &entity), 1.975);
        entity
            .metadata
            .insert(META_STAND_FLAGS, EntityDataValue::Byte(STAND_MARKER));
        assert_eq!(entity_height(ARMOR_STAND, &entity), 0.0);
        assert_eq!(entity_height("minecraft:zombie", &entity), 1.95);
    }

    #[test]
    fn atlas_sprites_cover_pings_colours_and_notches() {
        let sprites: Vec<_> = atlas_sprites().collect();
        assert_eq!(sprites.len(), 6 + 22);
        assert!(sprites[0].0.ends_with("icon/ping_5.png"));
        assert!(sprites[5].0.ends_with("icon/ping_unknown.png"));
        assert!(sprites[6].0.ends_with("boss_bar/pink_background.png"));
        assert!(sprites[7].0.ends_with("boss_bar/pink_progress.png"));
        assert!(sprites[27].0.ends_with("boss_bar/notched_20_progress.png"));
        assert_eq!(boss_src(1, 50.0), [256.0, 158.0, 50.0, 5.0]);
        // Container sheets own the atlas from row 256 down; every boss cell must sit above it.
        for (path, _, y, _, h) in &sprites {
            assert!(y + h <= 256, "{path} reaches into the container sheets");
        }
        assert_eq!(ping_src(5), [55.0, 152.0, 10.0, 8.0]);
    }

    #[test]
    fn heads_take_cells_and_recycle_the_oldest() {
        let face = || Image {
            width: 8,
            height: 8,
            rgba: vec![1; 256],
        };
        let mut heads = TabHeads::default();
        for i in 0..HEAD_CELLS + 1 {
            heads.accept(format!("h{i}"), face(), face());
        }
        assert!(!heads.cells.contains_key("h0"));
        assert_eq!(heads.cells["h128"], 0);
        assert_eq!(heads.drain_uploads().count(), (HEAD_CELLS + 1) * 2);
        let last = head_origin(HEAD_CELLS * 2 - 1);
        assert!(last.0 + 8 <= 640 && last.1 + 8 <= 1280);
        assert_ne!(head_origin(0), heads::default_origin(SkinModel::Slim));
    }

    fn world() -> World {
        let mut world = World::new(Dimension::OVERWORLD);
        world.players.apply_update(
            &mako_protocol::v774::entities::clientbound::PlayerInfoUpdate {
                actions: 0x01 | 0x08 | 0x10,
                entries: (0..30u128)
                    .map(
                        |i| mako_protocol::v774::entities::clientbound::PlayerInfoEntry {
                            uuid: i,
                            name: Some(format!("p{i:02}")),
                            listed: Some(true),
                            latency: Some(i as i32 * 50),
                            ..Default::default()
                        },
                    )
                    .collect(),
            },
        );
        world
    }

    #[test]
    fn the_tab_list_lays_out_columns_and_caches_until_a_packet() {
        let mut world = world();
        let board = &mut world.ui.scoreboard;
        objective(board, "kills", 0, None);
        board.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_LIST,
            objective: "kills".into(),
        });
        score(board, "kills", "p03", 12345);
        world.ui.apply_tab_list(&TabListPacket {
            header: text("Welcome\nto the server"),
            footer: text(""),
        });
        let heads = TabHeads::default();
        let mut tab = TabList::default();
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        let mut requested = 0;
        let source = TabSource {
            world: &world,
            lang: &lang(),
            heads: &heads,
            faces: true,
            badge: &|_| Badge::None,
            badges: (0, true),
        };
        let style = crate::ui_style::UiStyle::default().tab;
        tab.sync(&mut ui, &source, style, &mut |_, _| requested += 1);
        assert_eq!((tab.cols, tab.rows), (2, 15));
        let (cell, bare) = (
            tab.cell,
            TabSource {
                faces: false,
                ..source
            },
        );
        tab.sync(&mut ui, &bare, style, &mut |_, _| {});
        assert_eq!(cell - tab.cell, HEAD_ADVANCE);
        tab.sync(&mut ui, &source, style, &mut |_, _| {});
        assert_eq!(tab.entries.len(), 30);
        assert_eq!(tab.header.len(), 2);
        assert!(tab.footer.is_empty());
        assert_eq!(tab.hearts, Some(false));
        assert!(tab.max_score > 0.0);
        let key = tab.key;
        tab.sync(&mut ui, &source, style, &mut |_, _| unreachable!());
        assert_eq!(tab.key, key);
        tab.draw(&mut ui, style);
        assert!(TabList::shows(&world, true));
    }

    #[test]
    fn mako_players_get_a_badge_and_a_wider_name_column() {
        let world = world();
        let heads = TabHeads::default();
        let mut tab = TabList::default();
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        let lang = lang();
        let plain = TabSource {
            world: &world,
            lang: &lang,
            heads: &heads,
            faces: true,
            badge: &|_| Badge::None,
            badges: (0, true),
        };
        let style = crate::ui_style::UiStyle::default().tab;
        tab.sync(&mut ui, &plain, style, &mut |_, _| {});
        let width = tab.max_name;
        let badged = TabSource {
            badge: &|_| Badge::Mako,
            badges: (1, true),
            ..plain
        };
        tab.sync(&mut ui, &badged, style, &mut |_, _| {});
        assert!(tab.entries.iter().all(|entry| entry.badge == Badge::Mako));
        assert!((tab.max_name - width - BADGE_ADVANCE).abs() < 1e-3);
        tab.draw(&mut ui, style);
    }

    /// `1.21.11-shots-fonts`, frames `chat_styles` and `window_shadow`: a container's title has no
    /// shadow but the one its text asks for.
    #[test]
    fn a_span_brings_its_own_shadow_or_none() {
        let span = |shadow| {
            let look = crate::v774_chat::SpanLook { font: None, shadow };
            [FlatSpan {
                look: Some(std::sync::Arc::new(look)),
                ..plain("ab".into(), WHITE)
            }]
        };
        let mut ui = Ui::new();
        ui.begin(320, 180, 2.0);
        let mut quads = |spans: &[FlatSpan], shadow| {
            let before = ui.quad_count();
            draw_spans(&mut ui, (0.0, 0.0), spans, 1.0, shadow);
            ui.quad_count() - before
        };
        assert_eq!(quads(&span(Some(0xffff_0000)), false), 4);
        assert_eq!(quads(&span(Some(0xffff_0000)), true), 4);
        assert_eq!(quads(&span(Some(0x00ff_0000)), true), 2);
        assert_eq!(quads(&span(None), true), 4);
        assert_eq!(quads(&span(None), false), 2);
    }

    #[test]
    fn a_name_with_a_shadow_has_one_badge() {
        let sheet = BitmapFont::from_atlas(&[]);
        let mut letters = crate::v774_world_letters::test_letters("é");
        let mut fonts = Fonts {
            sheet: &sheet,
            letters: &mut letters,
        };
        let mut quads = |shadow, badge| {
            let row = fonts.row(&[plain("é".into(), WHITE)], shadow);
            let mut mesh = EntityMesh::default();
            let axes = (Vec3::X, Vec3::Y);
            let style = LabelStyle::default();
            draw_row(&mut mesh, Vec3::ZERO, axes, &row, (false, badge), style);
            mesh.quad_count()
        };
        // A box, and each letter once faint and once in view.
        assert_eq!(quads(false, Badge::None), 3);
        assert_eq!(quads(true, Badge::None), 5);
        let badge = quads(false, Badge::Mako) - 3;
        assert!(badge > 0);
        assert_eq!(quads(true, Badge::Mako), 5 + badge);
    }

    #[test]
    fn name_tags_draw_letters_beyond_the_sheet() {
        use crate::v774_world_letters::{sheet_codes, test_letters};
        let mut board = Scoreboard::default();
        objective(&mut board, "life", 0, None);
        board.apply_objective(&SetObjective {
            name: "life".into(),
            action: ObjectiveAction::Update {
                display_name: text("❤"),
                render_type: 0,
                number_format: None,
            },
        });
        board.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_BELOW_NAME,
            objective: "life".into(),
        });
        score(&mut board, "life", "p01", 20);
        let mut letters = test_letters("❤»é");
        let tags = NameTags::default();
        let below = tags.below_line(&mut letters, &board, "p01", &lang());
        let codes = sheet_codes(&below.expect("an objective below the name"));
        assert_eq!(codes, [Some('2'), Some('0'), Some(' '), None]);
        let row = tags.row(&mut letters, &[plain("é»p".into(), WHITE)]);
        assert_eq!(sheet_codes(&row), [None, None, Some('p')]);
    }

    #[test]
    fn a_boss_bar_shows_a_pixel_for_any_health() {
        assert_eq!(boss_fill(0.0), 0.0);
        assert_eq!(boss_fill(0.001), 1.0);
        assert_eq!(boss_fill(0.5), 91.0);
        assert_eq!(boss_fill(1.0), BOSS_WIDTH);
    }

    #[test]
    fn the_sidebar_measures_and_draws_and_boss_bars_ease() {
        let mut world = world();
        let board = &mut world.ui.scoreboard;
        objective(board, "side", 0, None);
        board.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_SIDEBAR,
            objective: "side".into(),
        });
        score(board, "side", "p01", 4);
        score(board, "side", "p02", 8);
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        let mut sidebar = Sidebar::default();
        sidebar.sync(&mut ui, &world.ui.scoreboard, "p01", &lang());
        assert_eq!(sidebar.lines.len(), 2);
        assert_eq!(plain_text(&sidebar.lines[0].name), "p02");
        assert!(sidebar.width >= sidebar.lines[0].name_width + sidebar.lines[0].score_width);
        let board_style = crate::ui_style::UiStyle::default().board;
        sidebar.draw(&mut ui, board_style, None);
        let corner = Placement {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
        };
        let screen = ui.size();
        let (vanilla, _) = sidebar.rect(screen, board_style, None).unwrap();
        let (moved, scale) = sidebar.rect(screen, board_style, Some(corner)).unwrap();
        assert_eq!((moved.w, moved.h, scale), (vanilla.w, vanilla.h, 1.0));
        assert!(moved.x < 3.0 && moved.y < 3.0 && vanilla.x > screen.0 / 2.0);

        let now = Instant::now();
        world.ui.apply_boss_event(&BossEvent {
            uuid: 7,
            action: BossBarAction::Add {
                title: text("Wither"),
                health: 1.0,
                color: 5,
                dividers: 2,
                flags: 0,
            },
        });
        let mut bosses = BossBars::default();
        bosses.sync(&mut ui, &world.ui, &lang(), now);
        assert_eq!(bosses.bars[0].notches, Some(1));
        assert_eq!(bosses.bars[0].progress(now), 1.0);
        world.ui.apply_boss_event(&BossEvent {
            uuid: 7,
            action: BossBarAction::UpdateHealth(0.5),
        });
        bosses.sync(&mut ui, &world.ui, &lang(), now);
        let halfway = now + std::time::Duration::from_millis(50);
        assert!((bosses.bars[0].progress(halfway) - 0.75).abs() < 1e-3);
        let done = now + std::time::Duration::from_millis(200);
        assert_eq!(bosses.bars[0].progress(done), 0.5);
        let boss_style = crate::ui_style::UiStyle::default().boss;
        bosses.draw(&mut ui, done, boss_style, None);
        let (vanilla, _) = bosses.rect(screen, boss_style, None).unwrap();
        let (moved, _) = bosses.rect(screen, boss_style, Some(corner)).unwrap();
        assert_eq!((moved.w, moved.h), (vanilla.w, vanilla.h));
        assert!(moved.y < 3.0 && vanilla.x > moved.x);
    }
}
