//! The two resource pack screens of the 1.21.11 client: the consent question for a pack a
//! server pushes, and the list where the player picks which packs from the `resourcepacks`
//! folder are on, and in which order.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mako_assets::{Image, MinecraftDir, ResourcePack};
use mako_client_base::server_packs::Offer;
use mako_protocol::v774::nbt::Nbt;
use mako_render::{Ui, Weight, rgb, rgba};

use crate::v774_chat::{FlatSpan, flatten, spans_width};
use crate::v774_containers::{ContainerTextures, Sprite};
use crate::v774_edit::{Field, Mods};
use crate::v774_frames::{self, Behind};
use crate::v774_options::{Lang, compose, draw_button, draw_text_at, shadowed};
use crate::v774_pack_shop::{self, ShopView};
use crate::v774_packs;
use crate::v774_pause::Pause;
use crate::v774_recipe_book::{HINT, HINT_SHADOW};
use crate::v774_server_hud::draw_span;
use crate::widgets::Rect;
use mako_client_base::game_options::GameOptions;

const SIZE: f32 = 8.0;
const BUTTON_W: f32 = 150.0;
const BUTTON_H: f32 = 20.0;
const WHITE: u32 = 0xffffff;
/// The most characters the search box takes (run 51204226391, `focus_long`).
const SEARCH_MAX: usize = 32;
const GRAY: u32 = 0xa0a0a0;
const TEXT: u32 = 0xe0e0e0;

/// The texts of both screens by their key in the language file, with the English ones for a
/// player whose file is missing.
const TEXTS: [(&str, &str); 34] = [
    ("gui.back", "Back"),
    ("gui.done", "Done"),
    ("gui.no", "No"),
    ("gui.packSelection.search", "Search..."),
    ("gui.proceed", "Proceed"),
    ("gui.yes", "Yes"),
    ("menu.disconnect", "Disconnect"),
    (
        "multiplayer.requiredTexturePrompt.line1",
        "This server requires the use of a custom resource pack.",
    ),
    (
        "multiplayer.requiredTexturePrompt.line2",
        "Rejecting this custom resource pack will disconnect you from this server.",
    ),
    (
        "multiplayer.texturePrompt.line1",
        "This server recommends the use of a custom resource pack.",
    ),
    (
        "multiplayer.texturePrompt.line2",
        "Would you like to download and install it automagically?",
    ),
    (
        "multiplayer.texturePrompt.serverPrompt",
        "%s\n\nMessage from server:\n%s",
    ),
    ("pack.available.title", "Available"),
    (
        "pack.dropConfirm",
        "Do you want to add the following packs to Minecraft?",
    ),
    (
        "pack.dropInfo",
        "Drag and drop files into this window to add packs",
    ),
    (
        "pack.dropRejected.message",
        "The following entries were not valid packs and were not copied:\n %s",
    ),
    ("pack.dropRejected.title", "Non-pack entries"),
    ("pack.incompatible", "Incompatible"),
    (
        "pack.incompatible.confirm.new",
        "This pack was made for a newer version of Minecraft and may not work correctly.",
    ),
    (
        "pack.incompatible.confirm.old",
        "This pack was made for an older version of Minecraft and may no longer work correctly.",
    ),
    (
        "pack.incompatible.confirm.title",
        "Are you sure you want to load this pack?",
    ),
    (
        "pack.incompatible.confirm.unknown",
        "This pack is broken or made for an unknown version of Minecraft and may not work correctly.",
    ),
    (
        "pack.incompatible.new",
        "(Made for a newer version of Minecraft)",
    ),
    (
        "pack.incompatible.old",
        "(Made for an older version of Minecraft)",
    ),
    ("pack.incompatible.unknown", "(Broken or incompatible)"),
    ("pack.nameAndSource", "%s (%s)"),
    ("pack.openFolder", "Open Pack Folder"),
    ("pack.selected.title", "Selected"),
    ("pack.source.builtin", "built-in"),
    ("resourcePack.high_contrast.name", "High Contrast"),
    ("resourcePack.programmer_art.name", "Programmer Art"),
    ("resourcePack.title", "Select Resource Packs"),
    (
        "resourcePack.vanilla.description",
        "The default look and feel of Minecraft",
    ),
    ("resourcePack.vanilla.name", "Default"),
];

struct Words(HashMap<&'static str, String>);

impl Words {
    fn new(lang: &Lang) -> Self {
        Self(
            TEXTS
                .iter()
                .map(|&(key, english)| {
                    let text = lang.get(key).cloned();
                    (key, text.unwrap_or_else(|| english.to_string()))
                })
                .collect(),
        )
    }

    fn get(&self, key: &str) -> &str {
        self.0.get(key).map_or("", String::as_str)
    }

    fn filled(&self, key: &str, args: &[&str]) -> String {
        let mut out = String::new();
        compose(&mut out, self.get(key), args);
        out
    }

    /// A pack of the game itself: its name says that it is built in under it.
    fn built_in(&self, description: &str) -> String {
        self.filled(
            "pack.nameAndSource",
            &[description, self.get("pack.source.builtin")],
        )
    }
}

/// The left edges of a question's title, message and row of buttons, from the widths of the first
/// two. The widest of the three makes a column in the middle of the window, and each stands in the
/// middle of that (18 questions in seven windows, run 52332162985).
fn question_column(screen: f32, title: f32, message: f32) -> [f32; 3] {
    let buttons = 2.0 * BUTTON_W + BUTTON_SPACING;
    let column = title.max(message).max(buttons);
    let left = ((screen - column) / 2.0).floor();
    [title, message, buttons].map(|width| left + ((column - width) / 2.0).floor())
}

/// A line of a question with its width.
struct Line {
    spans: Vec<FlatSpan>,
    width: f32,
}

impl Line {
    fn new(ui: &mut Ui, spans: Vec<FlatSpan>) -> Self {
        let width = spans_width(ui, &spans);
        Self { spans, width }
    }

    fn plain(ui: &mut Ui, text: String) -> Self {
        Self::new(ui, plain_spans(text))
    }

    fn draw(&self, ui: &mut Ui, x: f32, y: f32) {
        for (offset, shadow) in [(1.0, true), (0.0, false)] {
            let mut pen = x + offset;
            for span in &self.spans {
                let weight = if span.bold {
                    Weight::SemiBold
                } else {
                    Weight::Regular
                };
                let own = span.look.as_ref().and_then(|look| look.shadow);
                let color = if !shadow {
                    rgb(span.color)
                } else if own.is_some() {
                    span.shadow(true).unwrap_or([0.0; 4])
                } else {
                    rgb((span.color & 0xfcfcfc) >> 2)
                };
                pen += draw_span(ui, pen, y + offset, span, weight, color);
            }
        }
    }
}

fn plain_spans(text: String) -> Vec<FlatSpan> {
    vec![FlatSpan {
        text,
        color: WHITE,
        bold: false,
        marks: 0,
        events: None,
        look: None,
    }]
}

fn widest(lines: &[Line]) -> f32 {
    lines
        .iter()
        .fold(0.0, |widest, line| widest.max(line.width))
}

/// Draws a message whose left edge is `x`, every line in the middle of the widest (81 lines of
/// run 52332162985).
fn draw_message(ui: &mut Ui, (x, y): (f32, f32), lines: &[Line]) {
    let middle = x + (widest(lines) / 2.0).floor();
    for (i, line) in lines.iter().enumerate() {
        let x = middle - (line.width / 2.0).floor();
        line.draw(ui, x, y + LINE_H * i as f32);
    }
}

/// The text that fits in `width`, with `...` when it was cut.
fn fitted(ui: &mut Ui, text: &str, width: f32) -> String {
    if ui.text_width(text, SIZE, Weight::Regular) <= width {
        return text.to_string();
    }
    let mut cut: String = text.chars().collect();
    while !cut.is_empty() && ui.text_width(&format!("{cut}..."), SIZE, Weight::Regular) > width {
        cut.pop();
    }
    format!("{cut}...")
}

/// The lines of a message, each paragraph (split at `\n`) broken at the last space that fits into
/// `room`, or inside a word that is longer than a line.
fn wrap(ui: &mut Ui, spans: &[FlatSpan], room: f32) -> Vec<Line> {
    let mut letters = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        let weight = if span.bold {
            Weight::SemiBold
        } else {
            Weight::Regular
        };
        for c in span.text.chars() {
            let width = match c {
                '\n' => 0.0,
                _ => ui.in_font(span.font(), |ui| {
                    ui.text_width(c.encode_utf8(&mut [0; 4]), SIZE, weight)
                }),
            };
            letters.push((c, index, width));
        }
    }
    let mut lines: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut start, mut space, mut width) = (0, None, 0.0);
    for (at, &(c, _, advance)) in letters.iter().enumerate() {
        if c == '\n' {
            lines.push(start..at);
            (start, space, width) = (at + 1, None, 0.0);
            continue;
        }
        width += advance;
        if c == ' ' {
            // A space the paragraph starts with counts (run 51202287776, `drop_after`).
            if at > start {
                space = Some(at);
            }
        } else if width > room && at > start {
            let end = space.take().unwrap_or(at);
            lines.push(start..end);
            start = if end == at { at } else { end + 1 };
            width = letters[start..=at].iter().map(|letter| letter.2).sum();
        }
    }
    lines.push(start..letters.len());
    lines
        .into_iter()
        .map(|line| {
            let parts = letters[line].chunk_by(|a, b| a.1 == b.1);
            let spans = parts.map(|part| FlatSpan {
                text: part.iter().map(|letter| letter.0).collect(),
                ..spans[part[0].1].clone()
            });
            let spans = spans.collect();
            Line::new(ui, spans)
        })
        .collect()
}

/// The same for a text in the usual looks.
pub fn wrap_text(ui: &mut Ui, text: &str, room: f32) -> Vec<String> {
    let lines = wrap(ui, &plain_spans(text.to_owned()), room).into_iter();
    let text = |line: Line| line.spans.into_iter().map(|span| span.text).collect();
    lines.map(text).collect()
}

/// "Do you want this server's pack?" Yes / No, or Proceed / Disconnect for a required pack.
///
/// Texts and layout are from the real 1.21.11 screen (oracle pack server mode, scenarios
/// `play_accept`, `play_decline`, `play_forced_accept`, `play_forced_decline`): the title, the
/// wrapped message and the buttons form one column, centred as a whole (9 + 8 + 9 per message
/// line + 24 + 20 GUI units); the server's prompt follows "Message from server:".
pub struct Consent {
    offer: Offer,
    words: Words,
    message: Vec<FlatSpan>,
    /// The message's lines for the room they were broken for.
    wrapped: RefCell<Option<(f32, Vec<Line>)>>,
    /// How many there are, for the button row (one line until drawn).
    lines: Cell<usize>,
    /// The left edge of that row, which depends on how wide the texts are.
    row: Cell<Option<f32>>,
}

const LINE_H: f32 = 9.0;
const TITLE_GAP: f32 = 8.0;
const BUTTON_GAP: f32 = 24.0;
const BUTTON_SPACING: f32 = 4.0;

impl Consent {
    pub fn new(offer: Offer, lang: &Lang) -> Self {
        let words = Words::new(lang);
        Self {
            message: Self::message(&offer, &words, lang),
            offer,
            words,
            wrapped: RefCell::new(None),
            lines: Cell::new(1),
            row: Cell::new(None),
        }
    }

    /// What the question says under its title, with the server's own message in its own looks.
    fn message(offer: &Offer, words: &Words, lang: &Lang) -> Vec<FlatSpan> {
        let string = |text: &str| Nbt::String(text.to_owned());
        let known = |key: &str, more: Vec<(String, Nbt)>| {
            let mut tag = vec![
                ("translate".to_owned(), string(key)),
                ("fallback".to_owned(), string(words.get(key))),
            ];
            tag.extend(more);
            Nbt::Compound(tag)
        };
        let question = if offer.forced {
            // The warning is bold and yellow (frame `pack_consent_forced`).
            let looks = vec![
                ("color".to_owned(), string("yellow")),
                ("bold".to_owned(), Nbt::Byte(1)),
            ];
            known("multiplayer.requiredTexturePrompt.line2", looks)
        } else {
            known("multiplayer.texturePrompt.line2", Vec::new())
        };
        let message = match &offer.prompt {
            Some(prompt) => {
                let with = Nbt::List(vec![question, prompt.clone()]);
                let more = vec![("with".to_owned(), with)];
                known("multiplayer.texturePrompt.serverPrompt", more)
            }
            None => question,
        };
        flatten(&message, lang)
    }

    pub fn offer(&self) -> &Offer {
        &self.offer
    }

    fn title(&self) -> &str {
        self.words.get(if self.offer.forced {
            "multiplayer.requiredTexturePrompt.line1"
        } else {
            "multiplayer.texturePrompt.line1"
        })
    }

    /// The column's top: title, message and buttons are centred as one block.
    fn top(size: (f32, f32), lines: usize) -> f32 {
        let total = LINE_H + TITLE_GAP + LINE_H * lines as f32 + BUTTON_GAP + BUTTON_H;
        ((size.1 - total) / 2.0).floor()
    }

    fn buttons(&self, size: (f32, f32)) -> [Rect; 2] {
        let y = Self::top(size, self.lines.get())
            + LINE_H
            + TITLE_GAP
            + LINE_H * self.lines.get() as f32
            + BUTTON_GAP;
        let left = self.row.get();
        let left = left.unwrap_or_else(|| question_column(size.0, 0.0, 0.0)[2]);
        [
            Rect::new(left, y, BUTTON_W, BUTTON_H),
            Rect::new(left + BUTTON_W + BUTTON_SPACING, y, BUTTON_W, BUTTON_H),
        ]
    }

    /// `Some(true)` for the first button, `Some(false)` for the second.
    pub fn press(&self, cursor: (f32, f32), size: (f32, f32)) -> Option<bool> {
        let [yes, no] = self.buttons(size);
        if yes.contains(cursor) {
            Some(true)
        } else if no.contains(cursor) {
            Some(false)
        } else {
            None
        }
    }

    /// `over_world`: a world is behind it and not the panorama of the screen that waits for one.
    pub fn draw(&self, ui: &mut Ui, cursor: (f32, f32), over_world: bool) {
        // The same shade as behind the menus (`consent_*`, run 52332162985); the renderer blurs
        // the world. The panorama is as bright as behind the screens beside it (`gap_pack`, run
        // 52337857893), and there the waiting screen has drawn the shade already.
        if over_world {
            Pause::draw_shade(ui);
        }
        let (w, h) = ui.size();
        let room = (w - 50.0).max(100.0);
        let title = Line::plain(ui, self.title().to_owned());
        let mut wrapped = self.wrapped.borrow_mut();
        if wrapped.as_ref().is_none_or(|(old, _)| *old != room) {
            *wrapped = Some((room, wrap(ui, &self.message, room)));
        }
        let lines = wrapped.as_ref().map_or(&[][..], |(_, lines)| lines);
        let [title_x, message_x, row] = question_column(w, title.width, widest(lines));
        self.lines.set(lines.len());
        self.row.set(Some(row));
        let top = Self::top((w, h), lines.len());
        title.draw(ui, title_x, top);
        draw_message(ui, (message_x, top + LINE_H + TITLE_GAP), lines);
        let labels = if self.offer.forced {
            ["gui.proceed", "menu.disconnect"]
        } else {
            ["gui.yes", "gui.no"]
        };
        for (rect, label) in self.buttons((w, h)).into_iter().zip(labels) {
            let label = self.words.get(label);
            draw_button(ui, rect, label, true, rect.contains(cursor), TEXT);
        }
    }
}

/// The resource pack format of 1.21.11 (`pack_version` in the client jar's `version.json`).
const PACK_FORMAT: (u32, u32) = (75, 0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Compat {
    Fits,
    Older,
    Newer,
    Unknown,
}

impl Compat {
    fn of(formats: Option<((u32, u32), (u32, u32))>) -> Self {
        match formats {
            None => Self::Unknown,
            Some((_, newest)) if newest < PACK_FORMAT => Self::Older,
            Some((oldest, _)) if oldest > PACK_FORMAT => Self::Newer,
            Some(_) => Self::Fits,
        }
    }

    /// The keys of what a hovered row says of the pack, and of what the question before enabling
    /// it says.
    fn texts(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Fits => None,
            Self::Older => Some(("pack.incompatible.old", "pack.incompatible.confirm.old")),
            Self::Newer => Some(("pack.incompatible.new", "pack.incompatible.confirm.new")),
            Self::Unknown => Some((
                "pack.incompatible.unknown",
                "pack.incompatible.confirm.unknown",
            )),
        }
    }
}

/// The folder's packs by the character codes of their names (capitals before `_` before small
/// letters, folders among files), then the game's own two (run 51052181280, `sort`).
fn sort_available(packs: &mut [Entry]) {
    packs.sort_by(|a, b| (a.builtin.is_some(), &a.name).cmp(&(b.builtin.is_some(), &b.name)));
}

/// A question or a notice over the lists.
#[derive(Debug, Clone)]
enum Dialog {
    /// Enable the incompatible pack with this `options.txt` id?
    Incompatible(String, Compat),
    /// Copy these files, dropped on the window, into the folder?
    Drop(Vec<PathBuf>),
    /// The names of the dropped files that are no packs.
    Rejected(String),
}

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    description: String,
    /// The `options.txt` id of a pack the game carries (`programmer_art`); `None` for a folder pack.
    builtin: Option<&'static str>,
    icon: Option<Arc<Image>>,
    compat: Compat,
    /// The icon cache key and the slot it got on the last frame.
    key: String,
    slot: Option<u16>,
}

impl Entry {
    fn folder(pack: &ResourcePack) -> Self {
        Self {
            name: pack.name.clone(),
            description: pack.description.clone(),
            builtin: None,
            icon: pack.full_icon().map(sheet_icon),
            compat: Compat::of(pack.formats),
            key: format!("pack:{}", pack.name),
            slot: None,
        }
    }

    /// What `options.txt` names this pack by.
    fn option_id(&self) -> &str {
        self.builtin.unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackAction {
    None,
    /// The screen closed; the caller saves the selection with [`PackScreen::entries`].
    Done,
    OpenFolder,
}

/// Available packs on the left, enabled packs on the right (the last one wins).
pub struct PackScreen {
    words: Words,
    /// The description of the Default row.
    default_description: String,
    available: Vec<Entry>,
    selected: Vec<Entry>,
    /// How far each list is scrolled, in GUI pixels.
    scroll: [f32; 2],
    /// The list whose scroll bar is held, and where on the thumb.
    dragging: Option<(usize, f32)>,
    dialog: Option<Dialog>,
    /// The lines of the question's message as the last draw wrapped it and the left edge of the
    /// button row.
    asked: std::cell::Cell<(usize, Option<f32>)>,
    folder: PathBuf,
    /// A dropped pack could not be copied and nothing has said so yet.
    copy_failed: bool,
    started_with: Vec<String>,
    /// The search box: only packs whose name or description contains its text are listed.
    search: Field,
    /// Whether the search box has the keyboard. A press on a pack takes it away (its frame turns
    /// grey), a press on the gap or an empty part of a list does not (run 51204226391).
    typing: bool,
    default_icon: Option<Arc<Image>>,
    default_slot: Option<u16>,
    shop: Option<ShopView>,
}

/// How far one notch of the wheel scrolls; half a notch scrolls half as far (run 51050048165,
/// `wheel`).
const WHEEL: f32 = 18.0;
/// The scroll bar's left edge from its list's rows, and its width.
const BAR_AT: f32 = 192.0;
const BAR_W: f32 = 6.0;
const INCOMPATIBLE: u32 = 0x770000;
/// The wash over a hovered row's icon, fitted to within 1 of 255 (run 51050048165,
/// `selected`).
const ICON_WASH: (u32, f32) = (0x909090, 0.625);
/// The most folders deep and files a dropped folder pack is copied.
const COPY_DEPTH: usize = 16;
const COPY_FILES: usize = 20_000;

/// Entry height, list top and panel width, measured on the real frames (oracle runs 50579217365
/// `packs_screen` and 50610935430 `packs_filter`, GUI scale 2): entries 36 apart from y 65, icon 32
/// square, text at 36, panels at x 0 (198 wide) and 228, headers at y 53, search box 200 x 15 at
/// y 30, list bottom at y 207.
const ROW: f32 = 36.0;
const COLUMN_W: f32 = 198.0;
/// Both lists are wider than what is seen of them: their shade repeats as in one of this width
/// (run 52306529290).
const LIST_W: f32 = 200.0;
const LIST_TOP: f32 = 65.0;
/// Below the list to the screen's bottom edge.
const BELOW_LIST: f32 = 33.0;
const TEXT_X: f32 = 36.0;
const DESC_GREY: u32 = 0xaaaaaa;
/// The description of a pack from the folder is darker than that of a pack of the game: 126 beside
/// 168 of 252 (run 52306529290).
const FOLDER_DESC_GREY: u32 = 0x808080;

/// The Default row, always selected and last: the game's own files.
const DEFAULT_ICON: u32 = 0x5d672e;

/// Optional packs the game carries as zips in its asset index: `options.txt` id, the key of the
/// name, and the description, which the zips have in English only.
const BUILTIN_PACKS: [(&str, &str, &str); 2] = [
    (
        "high_contrast",
        "resourcePack.high_contrast.name",
        "Enhances the UI contrast of Minecraft",
    ),
    (
        "programmer_art",
        "resourcePack.programmer_art.name",
        "The classic look of Minecraft",
    ),
];
const GAME_VERSION: &str = "1.21.11";
const USER_ICON: u32 = 0x808080;

/// The picture of a pack without one.
pub const UNKNOWN_PACK: &str = "assets/minecraft/textures/misc/unknown_pack.png";

/// The icon sheet takes 128 pixel squares only; a `pack.png` may be any size.
const SHEET_ICON: u32 = 128;

/// A picture from a file in the size of the icon sheet.
pub fn sheet_picture(bytes: &[u8]) -> Option<Image> {
    let image = mako_assets::decode_png(bytes).ok()?;
    let usable = image.width > 0 && image.height > 0;
    usable.then(|| Arc::unwrap_or_clone(sheet_icon(image)))
}

fn sheet_icon(image: Image) -> Arc<Image> {
    if image.width == SHEET_ICON && image.height == SHEET_ICON {
        return Arc::new(image);
    }
    let mut rgba = Vec::with_capacity((SHEET_ICON * SHEET_ICON * 4) as usize);
    for y in 0..SHEET_ICON {
        for x in 0..SHEET_ICON {
            let at = (y * image.height / SHEET_ICON) * image.width + x * image.width / SHEET_ICON;
            let at = at as usize * 4;
            rgba.extend_from_slice(image.rgba.get(at..at + 4).unwrap_or(&[0; 4]));
        }
    }
    Arc::new(Image {
        width: SHEET_ICON,
        height: SHEET_ICON,
        rgba,
    })
}

/// One row of a list as drawn: a pack, or the Default row.
struct Shown<'a> {
    name: &'a str,
    description: &'a str,
    description_color: u32,
    icon: u32,
    slot: Option<u16>,
    /// Index into `available` or `selected`; `None` for the Default row.
    index: Option<usize>,
}

impl<'a> Shown<'a> {
    fn entry(entry: &'a Entry, index: usize) -> Self {
        Self {
            name: &entry.name,
            description: &entry.description,
            description_color: if entry.builtin.is_some() {
                DESC_GREY
            } else {
                FOLDER_DESC_GREY
            },
            icon: USER_ICON,
            slot: entry.slot,
            index: Some(index),
        }
    }
}

/// `text` cut at the last space that fits `width`, or between letters without one, and the rest (cut with `...` when it does not
/// fit a second line).
fn two_lines<'a>(ui: &mut Ui, text: &'a str, width: f32) -> (&'a str, &'a str) {
    if ui.text_width(text, SIZE, Weight::Regular) <= width {
        return (text, "");
    }
    let mut cut = 0;
    for (at, _) in text.match_indices(' ') {
        if ui.text_width(&text[..at], SIZE, Weight::Regular) > width {
            break;
        }
        cut = at;
    }
    if cut == 0 {
        // Without a space a line ends after the last letter that fits (run 52133516530, `ja`).
        for (at, _) in text.char_indices().skip(1) {
            if ui.text_width(&text[..at], SIZE, Weight::Regular) > width {
                break;
            }
            cut = at;
        }
    }
    if cut == 0 {
        return (text, "");
    }
    (&text[..cut], text[cut..].trim_start())
}

impl PackScreen {
    pub fn open(dir: &MinecraftDir, options: &GameOptions, lang: &Lang) -> Self {
        let words = Words::new(lang);
        let mut available: Vec<Entry> = Vec::new();
        let store = dir
            .asset_index_for_version(GAME_VERSION)
            .ok()
            .and_then(|index| dir.asset_store(&index).ok());
        for (id, name, description) in BUILTIN_PACKS {
            let icon = store
                .as_ref()
                .and_then(|store| v774_packs::builtin_pack(store, id))
                .and_then(|pack| pack.full_icon())
                .map(sheet_icon);
            available.push(Entry {
                name: words.get(name).to_string(),
                description: words.built_in(description),
                builtin: Some(id),
                icon,
                compat: Compat::Fits,
                key: format!("pack:{id}"),
                slot: None,
            });
        }
        if let Ok(packs) = dir.resource_packs() {
            available.extend(packs.iter().map(Entry::folder));
        }
        sort_available(&mut available);
        let mut selected = Vec::new();
        for entry in &options.resource_packs {
            if let Some(name) = v774_packs::entry_name(entry)
                && let Some(i) = available.iter().position(|pack| pack.option_id() == name)
            {
                selected.push(available.remove(i));
            }
        }
        let started_with = selected
            .iter()
            .map(|entry| entry.option_id().to_string())
            .collect();
        let read = |name: &str| {
            dir.version(GAME_VERSION)
                .ok()
                .and_then(|mut jar| jar.read(name).ok())
                .and_then(|bytes| mako_assets::decode_png(&bytes).ok())
                .map(sheet_icon)
        };
        Self {
            default_description: words.built_in(words.get("resourcePack.vanilla.description")),
            words,
            available,
            selected,
            scroll: [0.0, 0.0],
            dragging: None,
            dialog: None,
            asked: std::cell::Cell::new((1, None)),
            folder: dir.resource_pack_dir(),
            copy_failed: false,
            started_with,
            search: Field::new(SEARCH_MAX),
            typing: true,
            default_icon: read("pack.png"),
            default_slot: None,
            shop: None,
        }
    }

    /// The `resourcePacks` value for options.txt.
    pub fn entries(&self) -> Vec<String> {
        self.selected
            .iter()
            .map(|entry| v774_packs::option_entry(entry.option_id()))
            .collect()
    }

    /// True when the enabled packs differ from when the screen opened.
    pub fn changed(&self) -> bool {
        self.selected
            .iter()
            .map(Entry::option_id)
            .ne(self.started_with.iter().map(String::as_str))
    }

    /// Gives every pack's picture a slot in the icon sheet (`resolve` uploads it on first use and
    /// answers the slot, `None` when the picture does not fit). A pack without one shows
    /// [`UNKNOWN_PACK`], also as another pack draws it. Called once a frame before drawing.
    pub fn resolve_icons(&mut self, resolve: &mut dyn FnMut(&str, Option<&Image>) -> Option<u16>) {
        for entry in self.available.iter_mut().chain(self.selected.iter_mut()) {
            entry.slot = resolve(&entry.key, entry.icon.as_deref());
        }
        self.default_slot = self
            .default_icon
            .as_ref()
            .and_then(|image| resolve("pack:vanilla", Some(image)));
        if let Some(name) = self.shop.as_mut().and_then(ShopView::poll) {
            self.list_installed(&name);
        }
    }

    fn list_installed(&mut self, name: &str) {
        let Ok(pack) = ResourcePack::open(&self.folder.join(name)) else {
            return;
        };
        let entry = Entry::folder(&pack);
        let known = self
            .available
            .iter()
            .chain(&self.selected)
            .any(|other| other.option_id() == entry.option_id());
        if !known {
            self.available.push(entry);
            sort_available(&mut self.available);
        }
    }

    /// Typing into the search box.
    pub fn key(&mut self, code: winit::keyboard::KeyCode, text: Option<&str>, mods: Mods) {
        if let Some(shop) = &mut self.shop {
            if code != winit::keyboard::KeyCode::Escape {
                shop.key(code, text, mods);
            }
            return;
        }
        if self.dialog.is_none() && self.typing && self.search.key(code, text, mods) {
            self.scroll = [0.0, 0.0];
        }
    }

    fn search_box(size: (f32, f32)) -> Rect {
        Rect::new((size.0 / 2.0 - 100.0).floor(), 30.0, 200.0, 15.0)
    }

    /// Escape on a question goes back to the lists. False when there is none.
    pub fn escape(&mut self) -> bool {
        self.shop.take().is_some() || self.dialog.take().is_some()
    }

    /// The folder to name, once, after a dropped pack could not be copied into it.
    pub fn take_copy_failure(&mut self) -> Option<String> {
        std::mem::take(&mut self.copy_failed).then(|| self.folder.display().to_string())
    }

    /// A file dropped on the window; the files of one drop arrive one by one.
    pub fn dropped(&mut self, path: PathBuf) {
        self.shop = None;
        match &mut self.dialog {
            Some(Dialog::Drop(paths)) => paths.push(path),
            _ => {
                self.dragging = None;
                self.dialog = Some(Dialog::Drop(vec![path]));
            }
        }
    }

    /// Copies the dropped packs into the folder, lists them, and returns the names of the
    /// files that are none.
    fn add(&mut self, paths: &[PathBuf]) -> Vec<String> {
        let mut rejected = Vec::new();
        if let Err(error) = std::fs::create_dir_all(&self.folder) {
            log::warn!("cannot create the resource pack folder: {error}");
        }
        for path in paths {
            let Some(name) = path.file_name() else {
                continue;
            };
            let Ok(pack) = ResourcePack::open(path) else {
                rejected.push(name.to_string_lossy().into_owned());
                continue;
            };
            let target = self.folder.join(name);
            // The real screen says so in a toast when a pack of that name is there already
            // (run 51052633005, `copyfail`).
            if target.exists() {
                log::warn!("resource pack {} is in the folder already", pack.name);
                self.copy_failed = true;
                continue;
            }
            let mut files = 0;
            if let Err(error) = copy_pack(path, &target, 0, &mut files) {
                log::warn!("cannot copy the resource pack {}: {error}", pack.name);
                self.copy_failed = true;
                continue;
            }
            self.available.push(Entry::folder(&pack));
            sort_available(&mut self.available);
        }
        rejected
    }

    fn matches(&self, name: &str, description: &str) -> bool {
        if self.search.text().is_empty() {
            return true;
        }
        let query = self.search.text().to_lowercase();
        name.to_lowercase().contains(&query) || description.to_lowercase().contains(&query)
    }

    fn column_x(size: (f32, f32), column: usize) -> f32 {
        if column == 0 {
            0.0
        } else {
            size.0 - COLUMN_W - 1.0
        }
    }

    fn bottom(size: (f32, f32)) -> f32 {
        size.1 - BELOW_LIST
    }

    /// The farthest a list scrolls: its header scrolls away with its rows.
    fn most(&self, size: (f32, f32), column: usize) -> f32 {
        let end = LIST_TOP + self.display_len(column) as f32 * ROW;
        (end - (Self::bottom(size) - 1.0)).max(0.0)
    }

    /// The scroll bar's track and the top and height of its thumb, when the list scrolls.
    fn bar(&self, size: (f32, f32), column: usize) -> Option<(Rect, f32, f32)> {
        let most = self.most(size, column);
        if most <= 0.0 {
            return None;
        }
        let view = Self::bottom(size) - 49.0;
        // The shown part's share of the track, at least 32 and at most 8 short of it (runs
        // 51050048165, `wheel`, and 51052633005, `barely`).
        let height = (view * view / (view + most))
            .floor()
            .clamp(32.0, (view - 8.0).max(32.0));
        let top = 49.0 + (self.scroll[column] * (view - height) / most).floor();
        let x = Self::row_x(size, column) + BAR_AT;
        Some((Rect::new(x, 49.0, BAR_W, view), top, height))
    }

    fn scroll_to(&mut self, size: (f32, f32), column: usize, at: f32) {
        self.scroll[column] = at.clamp(0.0, self.most(size, column));
    }

    /// The pointer moved with the button down on a scroll bar.
    pub fn drag(&mut self, cursor: (f32, f32), size: (f32, f32)) {
        let Some((column, held)) = self.dragging else {
            return;
        };
        let Some((track, _, height)) = self.bar(size, column) else {
            return;
        };
        let share = (cursor.1 - held - track.y) / (track.h - height).max(1.0);
        self.scroll_to(size, column, share * self.most(size, column));
    }

    pub fn release(&mut self) {
        self.dragging = None;
    }

    /// The right list's rows and header sit 2 px into its panel.
    fn row_x(size: (f32, f32), column: usize) -> f32 {
        Self::column_x(size, column) + 2.0 * column as f32
    }

    fn row_rect(&self, size: (f32, f32), column: usize, row: usize) -> Rect {
        let width = if self.bar(size, column).is_some() {
            COLUMN_W - 6.0
        } else {
            COLUMN_W
        };
        Rect::new(
            Self::row_x(size, column),
            LIST_TOP + row as f32 * ROW - self.scroll[column],
            width,
            ROW,
        )
    }

    /// Which part of an enabled pack's icon the pointer is on: the left half takes it out, the
    /// right half's top and bottom move it. The boundaries are at 16 of 32 (run 51050048165,
    /// `selected`).
    fn icon_part(rect: Rect, cursor: (f32, f32)) -> (bool, bool) {
        let left = cursor.0 - (rect.x + 2.0) < 16.0;
        let top = cursor.1 - (rect.y + 1.0) < 16.0;
        (left, top)
    }

    fn download_button(size: (f32, f32)) -> Rect {
        let search = Self::search_box(size);
        Rect::new(search.x + search.w + 6.0, 27.0, 60.0, BUTTON_H)
    }

    fn footer(size: (f32, f32)) -> [Rect; 2] {
        let y = size.1 - 26.0;
        let left = (size.0 / 2.0).floor() - 154.0;
        [
            Rect::new(left, y, BUTTON_W, BUTTON_H),
            Rect::new(
                left + BUTTON_W + BUTTON_SPACING + 154.0 - 150.0,
                y,
                BUTTON_W,
                BUTTON_H,
            ),
        ]
    }

    /// The pack lists as drawn, filtered by the search box: Selected ends with the Default row.
    fn list(&self, column: usize) -> &[Entry] {
        if column == 0 {
            &self.available
        } else {
            &self.selected
        }
    }

    fn default_name(&self) -> &str {
        self.words.get("resourcePack.vanilla.name")
    }

    fn display_len(&self, column: usize) -> usize {
        let packs = self
            .list(column)
            .iter()
            .filter(|entry| self.matches(&entry.name, &entry.description))
            .count();
        packs
            + usize::from(
                column == 1 && self.matches(self.default_name(), &self.default_description),
            )
    }

    fn shown(&self, column: usize, row: usize) -> Shown<'_> {
        let found = self
            .list(column)
            .iter()
            .enumerate()
            .filter(|(_, entry)| self.matches(&entry.name, &entry.description))
            .nth(row);
        match found {
            Some((index, entry)) => Shown::entry(entry, index),
            None => Shown {
                name: self.default_name(),
                description: &self.default_description,
                description_color: DESC_GREY,
                icon: DEFAULT_ICON,
                slot: self.default_slot,
                index: None,
            },
        }
    }

    pub fn scroll(&mut self, cursor: (f32, f32), size: (f32, f32), notches: i32) {
        if let Some(shop) = &mut self.shop {
            shop.scroll(size, notches);
            return;
        }
        if self.dialog.is_some() {
            return;
        }
        let column = usize::from(cursor.0 >= (size.0 / 2.0).floor());
        let at = self.scroll[column] - notches as f32 * WHEEL;
        self.scroll_to(size, column, at);
    }

    pub fn press(&mut self, cursor: (f32, f32), size: (f32, f32)) -> PackAction {
        if let Some(shop) = &mut self.shop {
            if shop.press(cursor, size) {
                self.shop = None;
            }
            return PackAction::None;
        }
        if self.dialog.is_some() {
            self.answer(cursor, size);
            return PackAction::None;
        }
        if v774_pack_shop::available() && Self::download_button(size).contains(cursor) {
            self.shop = ShopView::open(self.folder.clone());
            return PackAction::None;
        }
        if Self::search_box(size).contains(cursor) {
            self.typing = true;
            return PackAction::None;
        }
        let [folder, done] = Self::footer(size);
        if done.contains(cursor) {
            return PackAction::Done;
        }
        if folder.contains(cursor) {
            return PackAction::OpenFolder;
        }
        if cursor.1 < 49.0 || cursor.1 >= Self::bottom(size) {
            return PackAction::None;
        }
        for column in 0..2 {
            if let Some((track, top, height)) = self.bar(size, column)
                && track.contains(cursor)
            {
                let on_thumb = cursor.1 >= top && cursor.1 < top + height;
                let held = if on_thumb {
                    cursor.1 - top
                } else {
                    height / 2.0
                };
                self.dragging = Some((column, held));
                self.drag(cursor, size);
                return PackAction::None;
            }
            for row in 0..self.display_len(column) {
                let rect = self.row_rect(size, column, row);
                if !rect.contains(cursor) {
                    continue;
                }
                self.typing = false;
                let Some(index) = self.shown(column, row).index else {
                    return PackAction::None;
                };
                if column == 0 {
                    let Some(entry) = self.available.get(index) else {
                        return PackAction::None;
                    };
                    if entry.compat == Compat::Fits {
                        self.enable(index);
                    } else {
                        let id = entry.option_id().to_string();
                        self.dialog = Some(Dialog::Incompatible(id, entry.compat));
                    }
                } else {
                    let (left, top) = Self::icon_part(rect, cursor);
                    let on_arrows = !left && cursor.0 < rect.x + 34.0;
                    if on_arrows {
                        self.move_selected(index, if top { -1 } else { 1 });
                    } else {
                        let entry = self.selected.remove(index);
                        self.available.push(entry);
                        sort_available(&mut self.available);
                    }
                }
                for column in 0..2 {
                    self.scroll_to(size, column, self.scroll[column]);
                }
                return PackAction::None;
            }
        }
        PackAction::None
    }

    /// A pack goes on top of the others, as in 1.8.9: there it wins over them.
    fn enable(&mut self, index: usize) {
        let entry = self.available.remove(index);
        self.selected.insert(0, entry);
    }

    /// A press on a question's buttons.
    fn answer(&mut self, cursor: (f32, f32), size: (f32, f32)) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let (lines, row) = self.asked.get();
        let layout = dialog.layout(size, lines, row);
        let pressed = layout.buttons.iter().position(|b| b.0.contains(cursor));
        let Some(pressed) = pressed else {
            return;
        };
        self.dialog = None;
        match dialog {
            Dialog::Incompatible(id, _) if pressed == 0 => {
                if let Some(index) = self.available.iter().position(|e| e.option_id() == id) {
                    self.enable(index);
                }
            }
            Dialog::Drop(paths) if pressed == 0 => {
                let rejected = self.add(&paths);
                if !rejected.is_empty() {
                    self.dialog = Some(Dialog::Rejected(rejected.join(", ")));
                }
            }
            _ => {}
        }
    }

    fn move_selected(&mut self, index: usize, by: i32) {
        let target = index as i32 + by;
        if target >= 0 && (target as usize) < self.selected.len() {
            self.selected.swap(index, target as usize);
        }
    }

    /// The pack list as the real client draws it (oracle run 50579217365, frame `packs_screen`,
    /// and 50995324333 for the scroll bar, the incompatible rows and the questions): title,
    /// grey hint, a 200 wide search box (typing filters both lists), two half-dark panels with
    /// underlined headers, 36 high entries (32 px icon, name, two lines of grey description)
    /// and the footer buttons.
    pub fn draw(&self, ui: &mut Ui, cursor: (f32, f32), textures: Option<&ContainerTextures>) {
        let (w, h) = ui.size();
        let size = (w, h);
        Pause::draw_shade(ui);
        if let Some(shop) = &self.shop {
            shop.draw(ui, cursor);
            return;
        }
        if let Some(dialog) = &self.dialog {
            self.asked.set(dialog.draw(ui, cursor, &self.words));
            return;
        }
        draw_text_at(ui, 4.0, self.words.get("resourcePack.title"), WHITE);
        draw_text_at(ui, 17.0, self.words.get("pack.dropInfo"), GRAY);
        let field = Self::search_box(size);
        v774_frames::field(ui, field, self.typing);
        let inside = (field.x + 4.0, field.y + 3.0, field.w - 8.0, 11.0);
        if self.search.text().is_empty() && !self.typing {
            for (offset, color) in [(1.0, HINT_SHADOW), (0.0, HINT)] {
                ui.text_slanted(
                    inside.0 + offset,
                    inside.1 + offset,
                    self.words.get("gui.packSelection.search"),
                    SIZE,
                    Weight::Regular,
                    rgb(color),
                    true,
                );
            }
        } else {
            self.search.draw(ui, inside, TEXT, 0x000000, self.typing);
        }
        if v774_pack_shop::available() {
            let button = Self::download_button(size);
            let hover = button.contains(cursor);
            draw_button(ui, button, "Download", true, hover, TEXT);
        }
        let bottom = Self::bottom(size);
        for (column, title) in ["pack.available.title", "pack.selected.title"]
            .into_iter()
            .enumerate()
        {
            let title = self.words.get(title);
            let x = Self::column_x(size, column);
            let panel_w = COLUMN_W + column as f32;
            let panel = Rect::new(x, 49.0, panel_w, bottom - 49.0);
            v774_frames::covered_list(ui, Behind::World, panel, LIST_W, self.scroll[column]);
            // The lines are as wide as the list, so the left ones start beside the screen.
            let line_x = if column == 0 { COLUMN_W - LIST_W } else { x };
            v774_frames::header_line(ui, Behind::World, (line_x, 49.0, LIST_W));
            v774_frames::footer_line(ui, Behind::World, (line_x, bottom, LIST_W));
            ui.set_clip(Some((x, 49.0, COLUMN_W, bottom - 49.0)));
            let top = 53.0 - self.scroll[column];
            let width = ui.text_width(title, SIZE, Weight::SemiBold);
            // Beside a scroll bar the header is centred over the narrower rows.
            let over = self.row_rect(size, column, 0);
            let at = (over.x + over.w / 2.0 - 1.0).floor() - (width / 2.0).floor();
            ui.rect(at, top + 9.0, width + 1.0, 1.0, rgb(0x3f3f3f), 0.0);
            ui.text(
                at + 1.0,
                top + 1.0,
                title,
                SIZE,
                Weight::SemiBold,
                rgb(0x3f3f3f),
            );
            ui.text(at, top, title, SIZE, Weight::SemiBold, rgb(WHITE));
            ui.rect(
                at - 1.0,
                top + 8.0,
                width + 1.0,
                1.0,
                rgba(0xffffff, 1.0),
                0.0,
            );
            for row in 0..self.display_len(column) {
                let rect = self.row_rect(size, column, row);
                if rect.y + ROW > 49.0 && rect.y < bottom {
                    let over = rect.contains(cursor) && cursor.1 >= 49.0 && cursor.1 < bottom;
                    self.draw_row(ui, textures, (column, row), rect, over.then_some(cursor));
                }
            }
            ui.set_clip(None);
            if let Some((track, top, height)) = self.bar(size, column) {
                let bar = Rect::new(track.x, track.y, BAR_W, track.h);
                v774_frames::scroll_bar(ui, bar, top, height);
            }
        }
        for (rect, label) in Self::footer(size)
            .into_iter()
            .zip(["pack.openFolder", "gui.done"])
        {
            let label = self.words.get(label);
            draw_button(ui, rect, label, true, rect.contains(cursor), TEXT);
        }
    }

    fn draw_row(
        &self,
        ui: &mut Ui,
        textures: Option<&ContainerTextures>,
        (column, row): (usize, usize),
        rect: Rect,
        cursor: Option<(f32, f32)>,
    ) {
        let item = self.shown(column, row);
        let compat = item.index.map_or(Compat::Fits, |index| {
            self.list(column)
                .get(index)
                .map_or(Compat::Fits, |entry| entry.compat)
        });
        if compat != Compat::Fits {
            ui.rect(
                rect.x + 1.0,
                rect.y,
                rect.w - 4.0,
                ROW - 2.0,
                rgb(INCOMPATIBLE),
                0.0,
            );
        }
        let (icon_x, icon_y) = (rect.x + 2.0, rect.y + 1.0);
        match item.slot {
            Some(slot) => ui.icon(icon_x, icon_y, 32.0, 32.0, slot, rgba(WHITE, 1.0)),
            None => ui.rect(icon_x, icon_y, 32.0, 32.0, rgba(item.icon, 1.0), 0.0),
        }
        // The Default row is always on and does not move.
        let hover = cursor.zip(item.index);
        if let Some((cursor, index)) = hover {
            ui.rect(
                icon_x,
                icon_y,
                32.0,
                32.0,
                rgba(ICON_WASH.0, ICON_WASH.1),
                0.0,
            );
            let mut sprite = |which: Sprite| {
                if let Some(src) = textures.and_then(|textures| textures.sprite(which)) {
                    ui.sprite(icon_x, icon_y, 32.0, 32.0, src, rgb(WHITE));
                }
            };
            let pick = |over: bool, lit: Sprite, plain: Sprite| if over { lit } else { plain };
            let on_icon = Rect::new(icon_x, icon_y, 32.0, 32.0).contains(cursor);
            let (left, top) = Self::icon_part(rect, cursor);
            if column == 0 {
                sprite(pick(
                    on_icon,
                    Sprite::PackSelectHighlighted,
                    Sprite::PackSelect,
                ));
            } else {
                let lit = on_icon && left;
                sprite(pick(
                    lit,
                    Sprite::PackUnselectHighlighted,
                    Sprite::PackUnselect,
                ));
                if index > 0 {
                    let lit = on_icon && !left && top;
                    sprite(pick(lit, Sprite::PackUpHighlighted, Sprite::PackUp));
                }
                if index + 1 < self.selected.len() {
                    let lit = on_icon && !left && !top;
                    sprite(pick(lit, Sprite::PackDownHighlighted, Sprite::PackDown));
                }
            }
        }
        let (name, description, color) = match compat.texts() {
            Some((why, _)) if hover.is_some() => (
                self.words.get("pack.incompatible"),
                self.words.get(why),
                DESC_GREY,
            ),
            _ => (item.name, item.description, item.description_color),
        };
        let text_w = rect.w - TEXT_X - 6.0;
        let name = fitted(ui, name, text_w);
        shadowed(ui, rect.x + TEXT_X, rect.y + 2.0, &name, WHITE);
        let (first, rest) = two_lines(ui, description, text_w);
        shadowed(ui, rect.x + TEXT_X, rect.y + 13.0, first, color);
        if !rest.is_empty() {
            let rest = fitted(ui, rest, text_w);
            shadowed(ui, rect.x + TEXT_X, rect.y + 22.0, &rest, color);
        }
    }
}

/// Where a question's lines and buttons sit.
struct Layout {
    /// The heights of the texts.
    title: f32,
    message: f32,
    buttons: Vec<(Rect, &'static str)>,
}

impl Dialog {
    /// The key of the title.
    fn title(&self) -> &'static str {
        match self {
            Self::Incompatible(..) => "pack.incompatible.confirm.title",
            Self::Drop(_) => "pack.dropConfirm",
            Self::Rejected(_) => "pack.dropRejected.title",
        }
    }

    /// Questions are a column centred as a whole, like the consent screen, with the buttons from
    /// `row`; the notice has its title at a fixed height (both measured, run 50995324333).
    fn layout(&self, size: (f32, f32), lines: usize, row: Option<f32>) -> Layout {
        let lines = lines as f32;
        let centre = (size.0 / 2.0).floor();
        if matches!(self, Self::Rejected(_)) {
            // Back is a sixth of the height and 96 more from the top (run 51052633005, at 240
            // and 360 high). A list of names long enough to reach it pushes it down.
            let y = ((size.1 / 6.0).floor() + 96.0)
                .max(90.0 + lines * LINE_H + 8.0)
                .min(size.1 - BUTTON_H - 2.0);
            return Layout {
                title: 70.0,
                message: 90.0,
                buttons: vec![(Rect::new(centre - 75.0, y, BUTTON_W, BUTTON_H), "gui.back")],
            };
        }
        let total = LINE_H + TITLE_GAP + LINE_H * lines + BUTTON_GAP + BUTTON_H;
        let top = ((size.1 - total) / 2.0).floor();
        let message = top + LINE_H + TITLE_GAP;
        let y = message + LINE_H * lines + BUTTON_GAP;
        let left = row.unwrap_or_else(|| question_column(size.0, 0.0, 0.0)[2]);
        Layout {
            title: top,
            message,
            buttons: vec![
                (Rect::new(left, y, BUTTON_W, BUTTON_H), "gui.yes"),
                (
                    Rect::new(left + BUTTON_W + BUTTON_SPACING, y, BUTTON_W, BUTTON_H),
                    "gui.no",
                ),
            ],
        }
    }

    fn message(&self, words: &Words) -> String {
        match self {
            Self::Incompatible(_, compat) => compat
                .texts()
                .map_or("", |(_, asked)| words.get(asked))
                .to_string(),
            Self::Drop(paths) => paths
                .iter()
                .filter_map(|path| path.file_name())
                .map(|name| name.to_string_lossy())
                .collect::<Vec<_>>()
                .join(", "),
            Self::Rejected(names) => words.filled("pack.dropRejected.message", &[names]),
        }
    }

    /// Draws the question and returns how many lines its message took and where its buttons start.
    fn draw(&self, ui: &mut Ui, cursor: (f32, f32), words: &Words) -> (usize, Option<f32>) {
        let (w, h) = ui.size();
        let message = plain_spans(self.message(words));
        let lines = wrap(ui, &message, (w - 50.0).max(100.0));
        let title = words.get(self.title()).to_owned();
        let title = Line::plain(ui, title);
        let [title_x, message_x, row] = if matches!(self, Self::Rejected(_)) {
            let middle = (w / 2.0).floor();
            [title.width, widest(&lines), 0.0].map(|width| middle - (width / 2.0).floor())
        } else {
            question_column(w, title.width, widest(&lines))
        };
        let count = lines.len().max(1);
        let layout = self.layout((w, h), count, Some(row));
        draw_message(ui, (message_x, layout.message), &lines);
        title.draw(ui, title_x, layout.title);
        for (rect, label) in layout.buttons {
            draw_button(
                ui,
                rect,
                words.get(label),
                true,
                rect.contains(cursor),
                TEXT,
            );
        }
        (count, Some(row))
    }
}

/// Copies a zip pack, or a folder pack without following links.
fn copy_pack(from: &Path, to: &Path, depth: usize, files: &mut usize) -> std::io::Result<()> {
    let kind = std::fs::symlink_metadata(from)?.file_type();
    if kind.is_symlink() || depth > COPY_DEPTH || *files >= COPY_FILES {
        return Err(std::io::Error::other(
            "the pack has links or too many files",
        ));
    }
    if kind.is_dir() {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_pack(&entry.path(), &to.join(entry.file_name()), depth + 1, files)?;
        }
    } else {
        *files += 1;
        std::fs::copy(from, to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(available: &[&str], selected: &[&str]) -> PackScreen {
        let entry = |name: &&str| Entry {
            name: (*name).into(),
            description: String::new(),
            builtin: None,
            icon: None,
            compat: Compat::Fits,
            key: format!("pack:{name}"),
            slot: None,
        };
        let builtin = |(id, name, description): &(&'static str, &str, &str)| Entry {
            name: Words::new(&Lang::new()).get(name).into(),
            description: (*description).into(),
            builtin: Some(*id),
            icon: None,
            compat: Compat::Fits,
            key: format!("pack:{id}"),
            slot: None,
        };
        let words = Words::new(&Lang::new());
        PackScreen {
            default_description: words.built_in(words.get("resourcePack.vanilla.description")),
            words,
            available: available
                .iter()
                .map(entry)
                .chain(BUILTIN_PACKS.iter().map(builtin))
                .collect(),
            selected: selected.iter().map(entry).collect(),
            scroll: [0.0, 0.0],
            dragging: None,
            dialog: None,
            asked: std::cell::Cell::new((1, None)),
            folder: PathBuf::new(),
            copy_failed: false,
            started_with: selected.iter().map(|name| (*name).to_string()).collect(),
            search: Field::new(SEARCH_MAX),
            typing: true,
            default_icon: None,
            default_slot: None,
            shop: None,
        }
    }

    const SIZE: (f32, f32) = (427.0, 240.0);

    #[test]
    fn clicking_moves_a_pack_between_the_columns_and_orders_them() {
        let mut screen = screen(&["a.zip", "b"], &[]);
        assert!(!screen.changed());
        let left = screen.row_rect(SIZE, 0, 0);
        screen.press((left.x + 5.0, left.y + 5.0), SIZE);
        assert_eq!(screen.entries(), ["a.zip"]);
        let left = screen.row_rect(SIZE, 0, 0);
        screen.press((left.x + 5.0, left.y + 5.0), SIZE);
        assert_eq!(screen.entries(), ["b", "a.zip"]);
        assert!(screen.changed());
        // The lower right of the first selected row's icon moves it down.
        let row = screen.row_rect(SIZE, 1, 0);
        screen.press((row.x + 26.0, row.y + 26.0), SIZE);
        assert_eq!(screen.entries(), ["a.zip", "b"]);
        // Clicking the row itself takes the pack out again.
        let row = screen.row_rect(SIZE, 1, 0);
        screen.press((row.x + 5.0, row.y + 20.0), SIZE);
        assert_eq!(screen.entries(), ["b"]);
    }

    #[test]
    fn built_in_packs_switch_and_default_stays_put() {
        let mut screen = screen(&["a.zip"], &[]);
        assert_eq!(
            screen.display_len(0),
            3,
            "High Contrast, Programmer Art, a.zip"
        );
        assert_eq!(screen.display_len(1), 1, "the Default pack");
        assert_eq!(screen.shown(0, 2).name, "Programmer Art");
        assert_eq!(screen.shown(1, 0).name, "Default");
        let row = screen.row_rect(SIZE, 0, 2);
        screen.press((row.x + 5.0, row.y + 5.0), SIZE);
        assert_eq!(screen.entries(), ["programmer_art"]);
        assert!(screen.changed());
        // The Default row is below the enabled packs and does not move.
        assert_eq!(screen.shown(1, 1).name, "Default");
        let row = screen.row_rect(SIZE, 1, 1);
        screen.press((row.x + 5.0, row.y + 5.0), SIZE);
        assert_eq!(screen.entries(), ["programmer_art"]);
    }

    #[test]
    fn a_folder_pack_is_described_in_a_darker_gray() {
        let screen = screen(&["a.zip"], &["b.zip"]);
        assert_eq!(screen.shown(0, 0).name, "a.zip");
        assert_eq!(screen.shown(0, 0).description_color, 0x808080);
        assert_eq!(screen.shown(0, 1).name, "High Contrast");
        assert_eq!(screen.shown(0, 1).description_color, 0xaaaaaa);
        assert_eq!(screen.shown(1, 0).description_color, 0x808080);
        assert_eq!(screen.shown(1, 1).name, "Default");
        assert_eq!(screen.shown(1, 1).description_color, 0xaaaaaa);
    }

    #[test]
    fn question_titles_are_where_the_real_ones_are() {
        // Title and message widths and the title's x of the probes `old_confirm`, `new_confirm`
        // and `drop_confirm`.
        for (title, message, x) in [
            (210.0, 370.0, 108.0),
            (210.0, 361.0, 108.0),
            (267.0, 166.0, 79.0),
        ] {
            assert_eq!(question_column(SIZE.0, title, message)[0], x);
        }
    }

    #[test]
    fn typing_filters_both_lists() {
        use winit::keyboard::KeyCode;
        let mut screen = screen(&["Alpha.zip", "beta"], &[]);
        for c in "PROG".chars() {
            screen.key(KeyCode::KeyA, Some(&c.to_string()), Mods::default());
        }
        assert_eq!(screen.display_len(0), 1);
        assert_eq!(screen.shown(0, 0).name, "Programmer Art");
        assert_eq!(screen.display_len(1), 0, "Default does not match");
        for _ in 0..4 {
            screen.key(KeyCode::Backspace, None, Mods::default());
        }
        assert_eq!(screen.display_len(0), 4);
        screen.key(KeyCode::KeyA, Some("def"), Mods::default());
        assert_eq!(screen.display_len(1), 1, "Default matches by name");
        // A press on a pack takes the keyboard from the box, a press on the box gives it back.
        let row = screen.row_rect(SIZE, 1, 0);
        screen.press((row.x + 5.0, row.y + 5.0), SIZE);
        screen.key(KeyCode::KeyA, Some("x"), Mods::default());
        assert_eq!(screen.search.text(), "def");
        screen.press((200.0, 37.0), SIZE);
        screen.key(KeyCode::KeyA, Some("x"), Mods::default());
        assert_eq!(screen.search.text(), "defx");
    }

    #[test]
    fn a_long_list_scrolls_by_pixels_under_its_scroll_bar() {
        // Eleven rows on the real 427 x 240 screen: 255 pixels of scroll and a 60 high thumb.
        let names = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let mut screen = screen(&names, &[]);
        let (track, top, height) = screen.bar(SIZE, 0).unwrap();
        assert_eq!((track.x, top, height), (192.0, 49.0, 60.0));
        assert_eq!(screen.row_rect(SIZE, 0, 0).w, 192.0);
        screen.scroll((100.0, 130.0), SIZE, -1);
        assert_eq!(screen.scroll[0], 18.0);
        screen.scroll((100.0, 130.0), SIZE, -40);
        assert_eq!(screen.scroll[0], 255.0);
        assert_eq!(screen.bar(SIZE, 0).unwrap().1, 147.0);
        assert_eq!(screen.row_rect(SIZE, 0, 10).y, 170.0);
        assert!(screen.bar(SIZE, 1).is_none());
        screen.press((193.0, 50.0), SIZE);
        assert_eq!(screen.scroll[0], 0.0);
        screen.drag((193.0, 300.0), SIZE);
        assert_eq!(screen.scroll[0], 255.0);
        screen.release();
        screen.drag((193.0, 0.0), SIZE);
        assert_eq!(screen.scroll[0], 255.0);
        // A window lower than the thumb.
        let mut ui = Ui::new();
        ui.begin(640, 120, 2.0);
        screen.draw(&mut ui, (0.0, 0.0), None);
        assert_eq!(screen.bar(ui.size(), 0).unwrap().2, 32.0);
    }

    #[test]
    fn a_pack_for_another_version_is_asked_about() {
        assert_eq!(Compat::of(Some(((34, 0), (34, u32::MAX)))), Compat::Older);
        assert_eq!(Compat::of(Some(((99, 0), (99, u32::MAX)))), Compat::Newer);
        assert_eq!(Compat::of(Some(((34, 0), (75, u32::MAX)))), Compat::Fits);
        assert_eq!(Compat::of(None), Compat::Unknown);
        let mut screen = screen(&["old"], &[]);
        screen.available[0].compat = Compat::Older;
        let row = screen.row_rect(SIZE, 0, 0);
        screen.press((row.x + 5.0, row.y + 5.0), SIZE);
        assert!(!screen.changed());
        // The message takes two lines on the real screen.
        screen.asked.set((2, None));
        let layout = screen.dialog.as_ref().unwrap().layout(SIZE, 2, None);
        // The real screen: title at y 80, buttons at y 139, at x 61 and 215.
        assert_eq!(layout.title, 80.0);
        let [yes, no] = [layout.buttons[0].0, layout.buttons[1].0];
        assert_eq!((yes.x, yes.y, no.x), (61.0, 139.0, 215.0));
        screen.press((no.x + 1.0, no.y + 1.0), SIZE);
        assert!(!screen.changed() && screen.dialog.is_none());
        screen.press((row.x + 5.0, row.y + 5.0), SIZE);
        screen.press((yes.x + 1.0, yes.y + 1.0), SIZE);
        assert_eq!(screen.entries(), ["old"]);
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn dropped_packs_are_copied_and_other_files_named() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        std::fs::create_dir_all(from.join("Folder pack")).unwrap();
        std::fs::write(
            from.join("Folder pack/pack.mcmeta"),
            r#"{"pack":{"min_format":75,"max_format":75,"description":"d"}}"#,
        )
        .unwrap();
        std::fs::write(from.join("notes.txt"), "x").unwrap();
        let mut screen = screen(&[], &[]);
        screen.folder = dir.path().join("resourcepacks");
        screen.dropped(from.join("Folder pack"));
        screen.dropped(from.join("notes.txt"));
        let yes = screen
            .dialog
            .as_ref()
            .unwrap()
            .layout(SIZE, 1, None)
            .buttons[0]
            .0;
        screen.press((yes.x + 1.0, yes.y + 1.0), SIZE);
        assert!(screen.folder.join("Folder pack/pack.mcmeta").is_file());
        assert_eq!(screen.shown(0, 0).name, "Folder pack");
        let dialog = screen.dialog.as_ref().unwrap();
        let layout = dialog.layout(SIZE, 2, None);
        assert_eq!(layout.title, 70.0);
        assert_eq!(screen.words.get(dialog.title()), "Non-pack entries");
        assert_eq!(layout.buttons[0].0.y, 136.0);
        assert!(screen.escape());
        assert!(!screen.escape());
        assert_eq!(screen.take_copy_failure(), None);
        // The same pack again: it is there already.
        screen.dropped(from.join("Folder pack"));
        let yes = screen
            .dialog
            .as_ref()
            .unwrap()
            .layout(SIZE, 1, None)
            .buttons[0]
            .0;
        screen.press((yes.x + 1.0, yes.y + 1.0), SIZE);
        assert!(screen.take_copy_failure().is_some());
        assert_eq!(screen.take_copy_failure(), None);
    }

    #[test]
    fn a_pack_icon_of_any_size_fits_the_sheet() {
        for side in [1, 32, 64, 128, 256] {
            let icon = sheet_icon(Image {
                width: side,
                height: side,
                rgba: vec![7; (side * side * 4) as usize],
            });
            assert_eq!((icon.width, icon.height), (SHEET_ICON, SHEET_ICON));
            assert_eq!(icon.rgba.len(), (SHEET_ICON * SHEET_ICON * 4) as usize);
        }
    }

    #[test]
    fn footer_buttons_close_and_open_the_folder() {
        let mut screen = screen(&[], &[]);
        let [folder, done] = PackScreen::footer(SIZE);
        assert_eq!(
            screen.press((done.x + 2.0, done.y + 2.0), SIZE),
            PackAction::Done
        );
        assert_eq!(
            screen.press((folder.x + 2.0, folder.y + 2.0), SIZE),
            PackAction::OpenFolder
        );
    }

    #[test]
    fn consent_buttons_answer_first_or_second() {
        let consent = Consent::new(
            Offer {
                uuid: 1,
                url: String::new(),
                hash: String::new(),
                forced: false,
                prompt: None,
            },
            &Lang::new(),
        );
        let [yes, no] = consent.buttons(SIZE);
        assert_eq!(consent.press((yes.x + 1.0, yes.y + 1.0), SIZE), Some(true));
        assert_eq!(consent.press((no.x + 1.0, no.y + 1.0), SIZE), Some(false));
        assert_eq!(consent.press((0.0, 0.0), SIZE), None);
    }

    fn offer(forced: bool, prompt: Option<&str>) -> Offer {
        Offer {
            uuid: 1,
            url: String::new(),
            hash: String::new(),
            forced,
            prompt: prompt.map(|text| Nbt::String(text.to_owned())),
        }
    }

    #[test]
    fn consent_layout_is_the_real_screens() {
        // Real 1.21.11 frame, 427 x 240 GUI: Yes at (61, 135) and No at (215, 135), 150 x 20,
        // with a one line message; four message lines move the row to y 148.
        let consent = Consent::new(
            Offer {
                uuid: 1,
                url: String::new(),
                hash: String::new(),
                forced: false,
                prompt: None,
            },
            &Lang::new(),
        );
        let [yes, no] = consent.buttons((427.0, 240.0));
        assert_eq!((yes.x, yes.y, yes.w), (61.0, 135.0, 150.0));
        assert_eq!((no.x, no.y), (215.0, 135.0));
        consent.lines.set(4);
        assert_eq!(consent.buttons((427.0, 240.0))[0].y, 148.0);
        consent.lines.set(5);
        assert_eq!(consent.buttons((427.0, 240.0))[0].y, 153.0);
    }

    #[test]
    fn a_question_stands_where_the_real_one_does_in_every_window() {
        // Window in GUI pixels; the message's lines and width; the top and the left edges of title,
        // message and buttons and the buttons' top, from the widgets of run 52332162985. The title
        // is 310 wide when the pack is optional and 294 when it is required.
        for ((w, h), title, lines, message, top, xs, row) in [
            (
                (320.0, 240.0),
                310.0,
                9,
                264.0,
                49.0,
                [5.0, 28.0, 8.0],
                171.0,
            ),
            (
                (320.0, 240.0),
                294.0,
                9,
                264.0,
                49.0,
                [13.0, 28.0, 8.0],
                171.0,
            ),
            (
                (427.0, 240.0),
                310.0,
                7,
                370.0,
                58.0,
                [58.0, 28.0, 61.0],
                162.0,
            ),
            (
                (427.0, 240.0),
                294.0,
                8,
                372.0,
                53.0,
                [66.0, 27.0, 61.0],
                166.0,
            ),
            (
                (500.0, 300.0),
                310.0,
                6,
                444.0,
                92.0,
                [95.0, 28.0, 98.0],
                187.0,
            ),
            (
                (500.0, 300.0),
                294.0,
                6,
                449.0,
                92.0,
                [102.0, 25.0, 97.0],
                187.0,
            ),
            (
                (640.0, 360.0),
                310.0,
                5,
                586.0,
                127.0,
                [165.0, 27.0, 168.0],
                213.0,
            ),
            (
                (640.0, 500.0),
                294.0,
                5,
                586.0,
                197.0,
                [173.0, 27.0, 168.0],
                283.0,
            ),
            (
                (500.0, 900.0),
                294.0,
                6,
                449.0,
                392.0,
                [102.0, 25.0, 97.0],
                487.0,
            ),
            (
                (320.0, 240.0),
                310.0,
                5,
                198.0,
                67.0,
                [5.0, 61.0, 8.0],
                153.0,
            ),
            (
                (640.0, 500.0),
                310.0,
                4,
                274.0,
                201.0,
                [165.0, 183.0, 168.0],
                278.0,
            ),
            (
                (500.0, 900.0),
                310.0,
                4,
                274.0,
                401.0,
                [95.0, 113.0, 98.0],
                478.0,
            ),
        ] {
            let name = format!("{w} x {h}, message {message}");
            assert_eq!(question_column(w, title, message), xs, "{name}");
            assert_eq!(Consent::top((w, h), lines), top, "{name}");
            let consent = Consent::new(offer(false, None), &Lang::new());
            consent.lines.set(lines);
            consent.row.set(Some(xs[2]));
            let [first, second] = consent.buttons((w, h));
            assert_eq!((first.x, first.y), (xs[2], row), "{name}");
            assert_eq!((second.x, second.y), (xs[2] + 154.0, row), "{name}");
        }
    }

    #[test]
    fn the_question_darkens_the_world_but_not_the_panorama() {
        let consent = Consent::new(offer(false, None), &Lang::new());
        let quads = |over_world| {
            let mut ui = Ui::new();
            ui.begin(854, 480, 2.0);
            consent.draw(&mut ui, (0.0, 0.0), over_world);
            ui.vertex_count() / 4
        };
        assert_eq!(quads(true), quads(false) + 1);
    }

    fn text_of(consent: &Consent) -> String {
        consent.message.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn consent_texts_are_the_real_ones() {
        let consent = Consent::new(offer(true, Some("Required")), &Lang::new());
        assert_eq!(
            consent.title(),
            "This server requires the use of a custom resource pack."
        );
        assert_eq!(
            text_of(&consent),
            "Rejecting this custom resource pack will disconnect you from this server.\n\nMessage from server:\nRequired"
        );
        let looks: Vec<_> = consent.message.iter().map(|s| (s.color, s.bold)).collect();
        assert_eq!(looks.first(), Some(&(0xffff55, true)));
        assert!(looks[1..].iter().all(|look| *look == (WHITE, false)));
        let consent = Consent::new(offer(false, None), &Lang::new());
        assert_eq!(
            consent.title(),
            "This server recommends the use of a custom resource pack."
        );
        assert_eq!(
            text_of(&consent),
            "Would you like to download and install it automagically?"
        );
    }

    #[test]
    fn the_language_file_names_everything() {
        let lang: Lang = [
            ("multiplayer.requiredTexturePrompt.line1", "Titel"),
            ("multiplayer.requiredTexturePrompt.line2", "Frage"),
            (
                "multiplayer.texturePrompt.serverPrompt",
                "%s\nVom Server: %s",
            ),
            ("pack.source.builtin", "mitgeliefert"),
        ]
        .map(|(key, text)| (key.to_string(), text.to_string()))
        .into();
        let consent = Consent::new(
            Offer {
                uuid: 1,
                url: String::new(),
                hash: String::new(),
                forced: true,
                prompt: Some(Nbt::String("100 %s".into())),
            },
            &lang,
        );
        assert_eq!(consent.title(), "Titel");
        assert_eq!(text_of(&consent), "Frage\nVom Server: 100 %s");
        assert_eq!(Words::new(&lang).built_in("Alt"), "Alt (mitgeliefert)");
    }

    #[test]
    fn every_text_used_here_has_a_key() {
        let words = Words::new(&Lang::new());
        let mut keys = vec!["pack.incompatible", "resourcePack.title", "pack.dropInfo"];
        for compat in [Compat::Older, Compat::Newer, Compat::Unknown] {
            let (why, asked) = compat.texts().unwrap();
            keys.extend([why, asked]);
        }
        for dialog in [
            Dialog::Incompatible(String::new(), Compat::Older),
            Dialog::Drop(Vec::new()),
            Dialog::Rejected(String::new()),
        ] {
            let layout = dialog.layout(SIZE, 1, None);
            keys.push(dialog.title());
            keys.extend(layout.buttons.iter().map(|(_, label)| *label));
        }
        for key in keys {
            assert!(!words.get(key).is_empty(), "{key}");
        }
    }
}
