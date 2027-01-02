use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_inventory::text_edit::{Clipboard, TextEdit};
use mako_protocol::Error;
use mako_protocol::v774::configuration::Registry;
use mako_protocol::v774::hud::ChatTypeBound;
use mako_protocol::v774::hud::clientbound::{
    CHAT_SUGGESTION_ADD, CHAT_SUGGESTION_REMOVE, CHAT_SUGGESTION_SET, ChatSuggestions,
    CommandCompletions, DeleteChat, DisguisedChat, PlayerChat,
};
use mako_protocol::v774::hud::serverbound as hud_sb;
use mako_protocol::v774::hud::{
    ChatTypeHolder, FilterMask, MAX_CHAT_MESSAGE_CHARS, PackedSignature, SIGNATURE_LEN,
};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::CommandNode;
use mako_protocol::v774::screens::serverbound::CustomClickAction;
use mako_protocol::v774::{PlayEvent, PlaySender};
use mako_render::{Color, Ui, Weight, rgb, rgba};
use mako_world_v774::{BlockRegistry, RegistryLookups};
use winit::keyboard::KeyCode;

pub use crate::chat::named;
use crate::chat::{NAMED, Span};
use crate::chat_history::ChatHistory;
use crate::clipboard::SystemClipboard;
use crate::font::Format;
use crate::game_options::{ChatVisibility, GameOptions};
use crate::keybinds::Action;
use crate::screenshot_actions;
use crate::text_field;
use crate::titles::ActionLine;
use crate::tooltip::TooltipScroll;
use crate::ui_style::ChatStyle;
use crate::v774_chat_events::{ClickEvent, HoverEvent, SpanEvents, parse_events, same_events};
pub use crate::v774_command_line::Doubt;
use crate::v774_command_line::{CommandLine, Hint, KnownNames};
use crate::v774_offers::{Names, Offers, block_properties};
use crate::v774_settings::ModernBind;
use crate::v774_suggest::{CHAT_ROWS, CommandTree, SuggestList};

const MAX_DEPTH: usize = 32;
const MAX_CHAT_FORMATS: usize = 256;
const SENDER: i32 = 0;
const TARGET: i32 = 1;
const CONTENT: i32 = 2;
const GRAY: u32 = 0xaaaaaa;
/// The options of 1.8.9 that 1.21.11 has no key for.
const OLD_KEYS: [Action; 4] = [
    Action::StreamStartStop,
    Action::StreamPauseUnpause,
    Action::StreamCommercials,
    Action::StreamToggleMic,
];

thread_local! {
    /// What the player's keys are called, by the name of the key bind.
    static KEY_NAMES: RefCell<HashMap<String, String>> = RefCell::default();
}

thread_local! {
    static NICK: RefCell<Option<(String, String)>> = RefCell::default();
}

/// Nick Hider: the own name `local` shows as `nick` in the texts of players from now on.
pub fn set_nick(local: &str, nick: Option<&str>) {
    let next = nick.filter(|_| !local.is_empty()).map(|nick| (local, nick));
    NICK.with_borrow_mut(|current| {
        if current.as_ref().map(|(l, n)| (l.as_str(), n.as_str())) != next {
            *current = next.map(|(l, n)| (l.to_owned(), n.to_owned()));
        }
    });
}

pub fn mask_nick(spans: &mut [FlatSpan]) {
    NICK.with_borrow(|nick| {
        let Some((local, shown)) = nick else {
            return;
        };
        for span in spans {
            if span.text.contains(local.as_str()) {
                span.text = span.text.replace(local.as_str(), shown);
            }
        }
    });
}

thread_local! {
    static TOOLTIP_SCROLL: RefCell<(bool, TooltipScroll)> = RefCell::default();
}

/// The Scroll Tooltips mod, at the start of a frame: how many lines a wheel notch moves, or off.
pub fn begin_tooltips(lines: Option<u32>) {
    TOOLTIP_SCROLL.with_borrow_mut(|(on, scroll)| {
        *on = lines.is_some();
        scroll.configure(lines);
        scroll.begin_frame();
    });
}

pub fn end_tooltips() {
    TOOLTIP_SCROLL.with_borrow_mut(|(_, scroll)| scroll.end_frame());
}

/// Whether a tooltip taller than the screen took the wheel.
pub fn scroll_tooltip(notches: i32) -> bool {
    TOOLTIP_SCROLL.with_borrow_mut(|(_, scroll)| scroll.wheel(notches))
}

/// The top of a tooltip box `height` high that would be at `y`.
fn scrolled_top(ui: &Ui, lines: &[Vec<FlatSpan>], y: f32, height: f32) -> f32 {
    let screen = ui.size().1;
    TOOLTIP_SCROLL.with_borrow_mut(|(on, scroll)| {
        if !*on || height <= screen {
            return y;
        }
        let mut hasher = std::hash::DefaultHasher::new();
        for span in lines.iter().flatten() {
            span.text.hash(&mut hasher);
        }
        TOOLTIP_PAD - scroll.show(hasher.finish(), height + 2.0 * TOOLTIP_PAD - screen)
    })
}

/// Tells the texts that name a key (`{"keybind":"key.jump"}`) which ones the player has set.
pub fn name_keys(options: &GameOptions, lang: &HashMap<String, String>) {
    let name = |bind| crate::v774_key_names::bind_name(bind, lang);
    let shared = Action::ALL
        .into_iter()
        .filter(|action| !OLD_KEYS.contains(action))
        .map(|action| (action.id(), name(options.keys.get(action))));
    let modern = ModernBind::ALL
        .iter()
        .map(|bind| (bind.id().to_string(), name(options.modern.bind(*bind))));
    let names = shared.chain(modern).collect();
    KEY_NAMES.with(|keys| *keys.borrow_mut() = names);
}

const DELETED_KEY: &str = "chat.deleted_marker";
const DELETED_TEXT: &str = "This chat message has been deleted by the server.";
const MAX_SPANS: usize = 256;
const MAX_LINES: usize = 100;
const SCROLL_ROWS: i32 = 7;
const SCROLLBAR_LEFT: f32 = 8.0;
const SCROLLBAR_ALPHA: f32 = 96.0 / 255.0;
const MAX_MESSAGES: usize = 256;
const MAX_VISIBLE_CLOSED: usize = 10;
const MAX_VISIBLE_OPEN: usize = 20;
/// The suggestion list: rows of 12 px ending 15 px above the bottom, black at 0xd0 alpha.
const ROW: f32 = 12.0;
const LIST_BOTTOM: f32 = 15.0;
const LIST_ALPHA: f32 = 208.0 / 255.0;
const SELECTED: u32 = 0xffff00;
const UNSELECTED: u32 = 0xaaaaaa;
const GHOST: u32 = 0x808080;
/// A command line's colours in the real frames of run 51077339595: words are grey, arguments take
/// these five in turn, and what the command tree does not take is red.
const COMMAND_WORD: u32 = 0xa8a8a8;
const COMMAND_ARGUMENTS: [u32; 5] = [0x54fcfc, 0xfcfc54, 0x54fc54, 0xfc54fc, 0xfca800];
const COMMAND_WRONG: u32 = 0xfc5454;
const COMMAND_ERROR: u32 = 0xfcfcfc;
const MAX_SERVER_SUGGESTIONS: usize = 4096;

const CHAT_SHOW: Duration = Duration::from_secs(10);
const SLIDE: Duration = Duration::from_millis(140);
const STACK_WITHIN: Duration = Duration::from_secs(60);
const NOTE: u32 = 0xaaaaaa;
const ACTION_BAR_SHOW: Duration = Duration::from_secs(3);
const LINE: f32 = 9.0;
/// The typed text's colour: 221 on every channel in the real 1.21.11 frames (`chat_input-typed`).
const INPUT_TEXT: u32 = 0xdddddd;
/// The grey bar left of a server message.
const TAG_BAR_WIDTH: f32 = 2.0;
/// Chat Text Size 0 would divide by zero; nothing is drawn below this anyway.
const MIN_SCALE: f32 = 0.01;
const BACKGROUND_EXTRA: f32 = 12.0;
/// Real frame `chat_queue-t2`: the pending row's background spans 2 to 328 at the default width,
/// its white text is half as opaque as a message's.
const QUEUE_LEFT: f32 = 2.0;
const QUEUE_ALPHA: f32 = 128.0 / 255.0;
/// Real frames at text sizes 1, 0.75, 0.5 and 0.25: the text starts 4 times the size from the left.
const TEXT_ORIGIN: f32 = 4.0;
pub(crate) const TEXT_SIZE: f32 = 8.0;
const INPUT_LEFT: f32 = 4.0;
/// Free space right of the line in the input strip: the real box is the window wide less 4 px and
/// starts at 4, so its text may run to the right edge of the window (real 1.21.11 frame `chat_input-long`).
const INPUT_RIGHT: f32 = 0.0;
const WRAP_WIDTH: f32 = 316.0;
/// Measured from real 1.21.11 frames: the lowest chat line ends 40 GUI px above the bottom, with
/// 1, 5, 10 and 18 lines and with the chat open or closed.
const BOTTOM_MARGIN: f32 = 40.0;
const INPUT_STRIP_HEIGHT: f32 = 14.0;
const ACTION_BAR_BOTTOM: f32 = 72.0;
/// The action bar fades out over its last second, like the real client's last 20 ticks.
const ACTION_BAR_FADE: Duration = Duration::from_secs(1);
const WHITE: u32 = 0xffffff;
const HOVER_MIN_WIDTH: f32 = 200.0;
const TOOLTIP_PAD: f32 = 4.0;
const TOOLTIP_PITCH: f32 = 10.0;
const TOOLTIP_TITLE_GAP: f32 = 2.0;
/// How much of a text's brightness its shadow has.
const SHADOW: f32 = 0.25;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatSpan {
    pub text: String,
    pub color: u32,
    pub bold: bool,
    /// `MARK_*` bits: italic, underline, strikethrough, obfuscated.
    pub marks: u8,
    pub events: Option<Arc<SpanEvents>>,
    /// `None` for what nearly every text has: the usual font and shadow.
    pub look: Option<Arc<SpanLook>>,
}

/// A font and a shadow of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpanLook {
    /// With its namespace; `None` for `minecraft:default`. A sprite or a head is a font of its own
    /// (`v774_text_objects`).
    pub font: Option<Box<str>>,
    /// Alpha, red, green and blue of the shadow. Text that has none gets one by it, and with an alpha
    /// of 0 a text that has one loses it (`1.21.11-shots-fonts`, frames `world_shadow` and `window_shadow`).
    pub shadow: Option<u32>,
}

impl FlatSpan {
    pub fn font(&self) -> Option<&str> {
        self.look.as_ref()?.font.as_deref()
    }

    /// Whether it is a sprite or a head, which a text without looks cannot show.
    pub fn is_object(&self) -> bool {
        self.font()
            .is_some_and(|font| font.starts_with(mako_render::mc_font::OBJECT))
    }

    /// The colour of its shadow in a text that has shadows, or has none.
    pub fn shadow(&self, usual: bool) -> Option<Color> {
        if let Some(color) = self.look.as_ref().and_then(|look| look.shadow) {
            let [a, r, g, b] = color.to_be_bytes().map(|part| f32::from(part) / 255.0);
            return (a > 0.0).then_some([r, g, b, a]);
        }
        let [r, g, b, a] = rgb(self.color);
        usual.then_some([r * SHADOW, g * SHADOW, b * SHADOW, a])
    }
}

pub const MARK_ITALIC: u8 = 1;
pub const MARK_UNDERLINE: u8 = 2;
pub const MARK_STRIKE: u8 = 4;
pub const MARK_OBFUSCATED: u8 = 8;

#[derive(Debug, Clone, PartialEq)]
struct Style {
    color: u32,
    bold: bool,
    marks: u8,
    events: Option<Arc<SpanEvents>>,
    look: Option<Arc<SpanLook>>,
}

const BASE: Style = Style {
    color: WHITE,
    bold: false,
    marks: 0,
    events: None,
    look: None,
};

fn style_of_span(span: &FlatSpan) -> Style {
    Style {
        color: span.color,
        bold: span.bold,
        marks: span.marks,
        events: span.events.clone(),
        look: span.look.clone(),
    }
}

fn apply_code(code: char, state: &Style, base: &Style) -> Style {
    let code = code.to_ascii_lowercase();
    if let Some((_, _, hex)) = NAMED.iter().find(|(_, k, _)| *k == code) {
        return Style {
            color: *hex,
            bold: false,
            marks: 0,
            events: state.events.clone(),
            look: state.look.clone(),
        };
    }
    match code {
        'l' => Style {
            bold: true,
            ..state.clone()
        },
        'o' => Style {
            marks: state.marks | MARK_ITALIC,
            ..state.clone()
        },
        'n' => Style {
            marks: state.marks | MARK_UNDERLINE,
            ..state.clone()
        },
        'm' => Style {
            marks: state.marks | MARK_STRIKE,
            ..state.clone()
        },
        'k' => Style {
            marks: state.marks | MARK_OBFUSCATED,
            ..state.clone()
        },
        'r' => base.clone(),
        _ => state.clone(),
    }
}

fn same_style(a: &Style, b: &Style) -> bool {
    a.color == b.color
        && a.bold == b.bold
        && a.marks == b.marks
        && a.look == b.look
        && same_events(&a.events, &b.events)
}

/// The most text one component may turn into. A resource pack can hold a translation that repeats
/// its argument, and such translations nested in each other double the text at every level.
const MAX_COMPONENT_BYTES: usize = 1024 * 1024;

thread_local! {
    /// What the component being flattened may still add; `None` outside of one.
    static TEXT_LEFT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Runs `flatten` for a whole component. One inside another (the name of a hovered item) shares
/// the budget of the outer one.
fn with_text_budget<T>(flatten: impl FnOnce() -> T) -> T {
    if TEXT_LEFT.get().is_some() {
        return flatten();
    }
    TEXT_LEFT.set(Some(MAX_COMPONENT_BYTES));
    let result = flatten();
    TEXT_LEFT.set(None);
    result
}

/// Takes `bytes` from the budget of the component being flattened; false when it is used up.
pub(crate) fn spend_text(bytes: usize) -> bool {
    let Some(left) = TEXT_LEFT.get() else {
        return true;
    };
    let after = left.checked_sub(bytes);
    TEXT_LEFT.set(Some(after.unwrap_or(0)));
    after.is_some()
}

fn push_piece(text: &str, style: &Style, out: &mut Vec<FlatSpan>) {
    if text.is_empty() || out.len() >= MAX_SPANS || !spend_text(text.len()) {
        return;
    }
    match out.last_mut() {
        Some(last)
            if last.color == style.color
                && last.bold == style.bold
                && last.marks == style.marks
                && last.look == style.look
                && same_events(&last.events, &style.events) =>
        {
            last.text.push_str(text);
        }
        _ => out.push(FlatSpan {
            text: text.to_string(),
            color: style.color,
            bold: style.bold,
            marks: style.marks,
            events: style.events.clone(),
            look: style.look.clone(),
        }),
    }
}

fn push_legacy(text: &str, base: &Style, out: &mut Vec<FlatSpan>) {
    let mut state = base.clone();
    let mut current = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{a7}' {
            current.push(c);
            continue;
        }
        let Some(code) = chars.next() else { break };
        let next = apply_code(code, &state, base);
        if !same_style(&next, &state) {
            push_piece(&current, &state, out);
            current.clear();
            state = next;
        }
    }
    push_piece(&current, &state, out);
}

/// The spans of a line of plain text with colour codes in it, white where none is.
pub fn coded_spans(text: &str) -> Vec<FlatSpan> {
    coded_spans_in(text, WHITE, 0)
}

/// Like `coded_spans`, with `color` and `marks` where no code says otherwise.
pub fn coded_spans_in(text: &str, color: u32, marks: u8) -> Vec<FlatSpan> {
    let base = Style {
        color,
        marks,
        ..BASE
    };
    let mut out = Vec::new();
    push_legacy(text, &base, &mut out);
    out
}

/// A line of the language file with texts of their own looks in its places.
pub fn fill_line(pattern: &str, args: &[Vec<FlatSpan>], color: u32) -> Vec<FlatSpan> {
    let base = Style { color, ..BASE };
    let mut out = Vec::new();
    with_text_budget(|| format_translation(pattern, args, &base, &mut out));
    out
}

fn style_of(tag: &Nbt, inherited: &Style) -> Style {
    let mut style = inherited.clone();
    if let Some(name) = tag.get("color").and_then(Nbt::as_str)
        && let Some(color) = named(name)
    {
        style.color = color;
    }
    style.bold = match tag.get("bold") {
        Some(Nbt::Byte(b)) => *b != 0,
        Some(Nbt::Int(i)) => *i != 0,
        Some(Nbt::String(s)) => s == "true",
        _ => inherited.bold,
    };
    for (key, mark) in [
        ("italic", MARK_ITALIC),
        ("underlined", MARK_UNDERLINE),
        ("strikethrough", MARK_STRIKE),
        ("obfuscated", MARK_OBFUSCATED),
    ] {
        let on = match tag.get(key) {
            Some(Nbt::Byte(b)) => *b != 0,
            Some(Nbt::Int(i)) => *i != 0,
            Some(Nbt::String(s)) => s == "true",
            _ => inherited.marks & mark != 0,
        };
        style.marks = (style.marks & !mark) | if on { mark } else { 0 };
    }
    let font = tag.get("font").and_then(Nbt::as_str);
    let shadow = tag.get("shadow_color").and_then(shadow_color);
    if font.is_some() || shadow.is_some() {
        let mut look = inherited.look.as_deref().cloned().unwrap_or_default();
        if let Some(id) = font {
            look.font = font_id(id);
        }
        look.shadow = shadow.or(look.shadow);
        style.look = (look != SpanLook::default()).then(|| Arc::new(look));
    }
    style
}

/// The name of a font with its namespace, `None` for the usual one.
fn font_id(id: &str) -> Option<Box<str>> {
    let id = match id.split_once(':') {
        Some(("", path)) => format!("minecraft:{path}"),
        Some(_) => id.to_owned(),
        None => format!("minecraft:{id}"),
    };
    (id != "minecraft:default").then(|| id.into())
}

/// A `shadow_color` as alpha, red, green and blue: a number, or a list of red, green, blue and alpha
/// from 0 to 1.
fn shadow_color(tag: &Nbt) -> Option<u32> {
    let Nbt::List(parts) = tag else {
        return tag.as_f64().map(|color| color as i64 as u32);
    };
    let [r, g, b, a] = parts.as_slice() else {
        return None;
    };
    let level = |part: &Nbt| {
        // A list of mixed kinds arrives with each value wrapped under an empty name.
        let level = part.get("").unwrap_or(part).as_f64()?;
        Some((level.clamp(0.0, 1.0) * 255.0) as u8)
    };
    Some(u32::from_be_bytes([
        level(a)?,
        level(r)?,
        level(g)?,
        level(b)?,
    ]))
}

fn format_translation(
    pattern: &str,
    args: &[impl AsRef<[FlatSpan]>],
    style: &Style,
    out: &mut Vec<FlatSpan>,
) {
    let mut text = String::new();
    fill_places(pattern, &mut text, |index, text| {
        if let Some(arg) = args.get(index) {
            push_legacy(text, style, out);
            text.clear();
            for span in arg.as_ref() {
                push_piece(&span.text, &style_of_span(span), out);
            }
        }
    });
    push_legacy(&text, style, out);
}

/// How many arguments the `%s` and `%n$s` places of a translation take.
fn arguments_needed(pattern: &str) -> usize {
    let (mut plain, mut numbered) = (0, 0);
    let mut rest = pattern;
    while let Some(at) = rest.find('%') {
        rest = &rest[at + 1..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if let Some(after) = rest.strip_prefix('%') {
            rest = after;
        } else if digits == 0 && rest.starts_with('s') {
            plain += 1;
        } else if rest[digits..].starts_with("$s") {
            numbered = numbered.max(rest[..digits].parse().unwrap_or(0));
        }
    }
    plain.max(numbered)
}

/// What a translated text shows: the text of the language, or the fallback the server gave, or the
/// key itself (`1.21.11-network/signs`, runs 52197944324 and 52199719732).
fn pattern_of<'a>(tag: &'a Nbt, key: &'a str, lang: &'a HashMap<String, String>) -> &'a str {
    let known = lang.get(key).map(String::as_str);
    known
        .or_else(|| tag.get("fallback").and_then(Nbt::as_str))
        .unwrap_or(key)
}

/// With too few arguments, or a place that is not a `%s`, the real client shows the pattern itself.
fn shown_as_it_is(pattern: &str, args: usize) -> bool {
    arguments_needed(pattern) > args || pattern.replace("%%", "").contains("%d")
}

/// The text of a component without its looks, letter for letter as the real client puts it into the
/// sign editor: formatting codes stay, and what cannot be written has a name in brackets.
pub fn bare_text(tag: &Nbt, lang: &HashMap<String, String>) -> String {
    let mut steps = MAX_BARE_STEPS;
    let mut out = String::new();
    BareText {
        lang,
        steps: &mut steps,
    }
    .write(tag, 0, &mut out);
    out
}

/// The most bytes a string of a packet has, whatever its letters are.
const MAX_BARE_TEXT: usize = 3 * mako_protocol::codec::MAX_STRING_CHARS;
/// The parts of a component and the letters of its translations that are looked at.
const MAX_BARE_STEPS: usize = 65_536;

/// The part of `text` that still fits into `room` bytes.
fn beginning(text: &str, room: usize) -> &str {
    let mut end = room.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn push_bare(text: &str, out: &mut String) {
    out.push_str(beginning(text, MAX_BARE_TEXT.saturating_sub(out.len())));
}

struct BareText<'a> {
    lang: &'a HashMap<String, String>,
    steps: &'a mut usize,
}

impl BareText<'_> {
    fn spend(&mut self, steps: usize) -> bool {
        let left = self.steps.checked_sub(steps);
        *self.steps = left.unwrap_or(0);
        left.is_some()
    }

    fn write(&mut self, tag: &Nbt, depth: usize, out: &mut String) {
        if depth > MAX_DEPTH || out.len() >= MAX_BARE_TEXT || !self.spend(1) {
            return;
        }
        match tag {
            Nbt::String(text) => push_bare(text, out),
            Nbt::Byte(number) => push_bare(&number.to_string(), out),
            Nbt::Short(number) => push_bare(&number.to_string(), out),
            Nbt::Int(number) => push_bare(&number.to_string(), out),
            Nbt::Long(number) => push_bare(&number.to_string(), out),
            Nbt::Float(number) => push_bare(&format!("{number:?}"), out),
            Nbt::Double(number) => push_bare(&format!("{number:?}"), out),
            Nbt::List(items) => {
                for item in items {
                    if *self.steps == 0 {
                        break;
                    }
                    self.write(item, depth + 1, out);
                }
            }
            Nbt::Compound(entries) if matches!(entries.as_slice(), [(name, _)] if name.is_empty()) =>
            {
                self.write(&entries[0].1, depth + 1, out);
            }
            Nbt::Compound(_) => {
                self.write_content(tag, depth, out);
                if let Some(extra) = tag.get("extra") {
                    self.write(extra, depth + 1, out);
                }
            }
            _ => {}
        }
    }

    fn write_content(&mut self, tag: &Nbt, depth: usize, out: &mut String) {
        let named = |key: &str| tag.get(key).and_then(Nbt::as_str);
        if let Some(text) = named("text") {
            push_bare(text, out);
        } else if let Some(key) = named("translate") {
            self.write_translation(tag, key, depth, out);
        } else if let Some(key) = named("keybind") {
            KEY_NAMES.with_borrow(|names| {
                push_bare(names.get(key).map_or(key, String::as_str), out);
            });
        } else if let Some(selector) = named("selector") {
            push_bare(selector, out);
        } else if let Some(sprite) = named("sprite") {
            let short = |name: &str| {
                let name = name.strip_prefix("minecraft:").unwrap_or(name);
                beginning(name, MAX_BARE_TEXT).to_owned()
            };
            let atlas = named("atlas").map(short).filter(|atlas| atlas != "blocks");
            let at = atlas.map(|atlas| format!("@{atlas}")).unwrap_or_default();
            push_bare(&format!("[{}{at}]", short(sprite)), out);
        } else if let Some(player) = tag.get("player") {
            let name = player
                .as_str()
                .or_else(|| player.get("name").and_then(Nbt::as_str));
            let name = beginning(name.unwrap_or("unknown player"), MAX_BARE_TEXT);
            push_bare(&format!("[{name} head]"), out);
        }
    }

    fn write_translation(&mut self, tag: &Nbt, key: &str, depth: usize, out: &mut String) {
        let mut args = Vec::new();
        if let Some(Nbt::List(items)) = tag.get("with") {
            for item in items {
                if *self.steps == 0 {
                    break;
                }
                let mut arg = String::new();
                self.write(item, depth + 1, &mut arg);
                args.push(arg);
            }
        }
        let pattern = beginning(pattern_of(tag, key, self.lang), MAX_BARE_TEXT);
        if !self.spend(pattern.len()) {
            return;
        }
        if shown_as_it_is(pattern, args.len()) {
            push_bare(pattern, out);
            return;
        }
        let mut filled = String::new();
        fill_places(pattern, &mut filled, |index, filled| {
            if let Some(arg) = args.get(index) {
                push_bare(arg, filled);
            }
        });
        push_bare(&filled, out);
    }
}

/// Goes through a translation: its text goes to `out`, and `place` writes each argument there.
fn fill_places<O: Extend<char>>(pattern: &str, out: &mut O, mut place: impl FnMut(usize, &mut O)) {
    let mut next = 0;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.extend([c]);
            continue;
        }
        let mut digits = String::new();
        while let Some(digit) = chars.next_if(char::is_ascii_digit) {
            digits.push(digit);
        }
        if !digits.is_empty() {
            chars.next_if_eq(&'$');
        }
        match chars.next() {
            Some('s' | 'd') => {
                let numbered = digits.parse::<usize>().ok().and_then(|i| i.checked_sub(1));
                place(numbered.unwrap_or(next), out);
                next += usize::from(numbered.is_none());
            }
            Some('%') => out.extend(['%']),
            Some(other) => out.extend(['%', other]),
            None => out.extend(['%']),
        }
    }
}

fn walk(
    tag: &Nbt,
    inherited: &Style,
    lang: &HashMap<String, String>,
    depth: usize,
    out: &mut Vec<FlatSpan>,
) {
    if depth > MAX_DEPTH || out.len() >= MAX_SPANS {
        return;
    }
    match tag {
        Nbt::String(text) => push_legacy(text, inherited, out),
        Nbt::Byte(number) => push_legacy(&number.to_string(), inherited, out),
        Nbt::Short(number) => push_legacy(&number.to_string(), inherited, out),
        Nbt::Int(number) => push_legacy(&number.to_string(), inherited, out),
        Nbt::Long(number) => push_legacy(&number.to_string(), inherited, out),
        Nbt::Float(number) => push_legacy(&format!("{number:?}"), inherited, out),
        Nbt::Double(number) => push_legacy(&format!("{number:?}"), inherited, out),
        // The first text of a list is the parent of the others (Minecraft Wiki, "Text component
        // format").
        Nbt::List(items) => {
            let Some((first, rest)) = items.split_first() else {
                return;
            };
            walk(first, inherited, lang, depth + 1, out);
            let style = style_with_events(root_of(first), inherited, lang, depth);
            for item in rest {
                walk(item, &style, lang, depth + 1, out);
            }
        }
        // A list of mixed kinds arrives with each plain value wrapped under an empty name.
        Nbt::Compound(entries) if matches!(entries.as_slice(), [(name, _)] if name.is_empty()) => {
            walk(&entries[0].1, inherited, lang, depth + 1, out);
        }
        Nbt::Compound(_) => {
            let style = &style_with_events(tag, inherited, lang, depth);
            if let Some(text) = tag.get("text").and_then(Nbt::as_str) {
                push_legacy(text, style, out);
            } else if let Some(key) = tag.get("translate").and_then(Nbt::as_str) {
                let args: Vec<Vec<FlatSpan>> = match tag.get("with") {
                    Some(Nbt::List(items)) => items
                        .iter()
                        .map(|arg| {
                            let mut inner = Vec::new();
                            walk(arg, style, lang, depth + 1, &mut inner);
                            inner
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                let pattern = pattern_of(tag, key, lang);
                if !spend_text(pattern.len()) {
                    // The text is long enough already.
                } else if shown_as_it_is(pattern, args.len()) {
                    push_legacy(pattern, style, out);
                } else {
                    format_translation(pattern, &args, style, out);
                }
            } else if let Some(object) = crate::v774_text_objects::id_of(tag) {
                let look = SpanLook {
                    font: Some(object),
                    shadow: style.look.as_ref().and_then(|look| look.shadow),
                };
                let style = Style {
                    look: Some(Arc::new(look)),
                    ..style.clone()
                };
                push_piece("\u{fffc}", &style, out);
            }
            if let Some(key) = tag.get("keybind").and_then(Nbt::as_str) {
                KEY_NAMES.with(|names| {
                    let names = names.borrow();
                    let name = names.get(key).map_or(key, String::as_str);
                    push_legacy(name, style, out);
                });
            }
            match tag.get("extra") {
                Some(Nbt::List(extra)) => {
                    for part in extra {
                        walk(part, style, lang, depth + 1, out);
                    }
                }
                Some(extra) => walk(extra, style, lang, depth + 1, out),
                None => {}
            }
        }
        _ => {}
    }
}

/// The text whose looks the ones added to `tag` start from: of a list, that is its first.
fn root_of(tag: &Nbt) -> &Nbt {
    let mut root = tag;
    while let Nbt::List(items) = root
        && let Some(first) = items.first()
    {
        root = first;
    }
    root
}

fn style_with_events(
    tag: &Nbt,
    inherited: &Style,
    lang: &HashMap<String, String>,
    depth: usize,
) -> Style {
    let mut style = style_of(tag, inherited);
    if let Some(events) = parse_events(tag, &inherited.events, lang, depth) {
        style.events = Some(events);
    }
    style
}

/// Hover text: no events of its own, white unless the component says otherwise.
pub fn walk_hover(
    tag: &Nbt,
    lang: &HashMap<String, String>,
    depth: usize,
    out: &mut Vec<FlatSpan>,
) {
    walk(tag, &BASE, lang, depth + 1, out);
    for span in out.iter_mut() {
        span.events = None;
    }
}

pub fn flatten(tag: &Nbt, lang: &HashMap<String, String>) -> Vec<FlatSpan> {
    flatten_in(tag, lang, WHITE)
}

/// Like `flatten`, with parts that set no colour taking `color`, as a
/// component nested in a coloured parent does.
pub fn flatten_in(tag: &Nbt, lang: &HashMap<String, String>, color: u32) -> Vec<FlatSpan> {
    flatten_marked(tag, lang, color, 0)
}

/// Like `flatten_in`, with `more` behind it in the looks the whole text has.
pub fn flatten_with(
    tag: &Nbt,
    lang: &HashMap<String, String>,
    color: u32,
    more: &str,
) -> Vec<FlatSpan> {
    let base = Style { color, ..BASE };
    let mut out = flatten_within(tag, lang, &base);
    push_legacy(more, &style_of(root_of(tag), &base), &mut out);
    out
}

/// Like `flatten_in`, with parts that set no mark of their own also taking
/// `marks`.
pub fn flatten_marked(
    tag: &Nbt,
    lang: &HashMap<String, String>,
    color: u32,
    marks: u8,
) -> Vec<FlatSpan> {
    let base = Style {
        color,
        bold: false,
        marks,
        events: None,
        look: None,
    };
    flatten_within(tag, lang, &base)
}

fn flatten_within(tag: &Nbt, lang: &HashMap<String, String>, base: &Style) -> Vec<FlatSpan> {
    let mut out = Vec::new();
    with_text_budget(|| walk(tag, base, lang, 0, &mut out));
    out.retain(|span| !span.text.is_empty());
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatFormat {
    key: String,
    parameters: Vec<i32>,
    style: Style,
}

impl ChatFormat {
    fn new(key: &str, parameters: &[i32]) -> Self {
        Self {
            key: key.into(),
            parameters: parameters.to_vec(),
            style: BASE,
        }
    }

    /// Real frames (oracle run 52824022613): a whisper is grey and italic from end to end.
    fn whisper(key: &str, parameters: &[i32]) -> Self {
        Self {
            style: Style {
                color: GRAY,
                marks: MARK_ITALIC,
                ..BASE
            },
            ..Self::new(key, parameters)
        }
    }

    /// The built-in chat types in the order of the real server's `minecraft:chat_type` registry
    /// (the shot harness has no registry).
    pub fn vanilla_list() -> Vec<Self> {
        [
            "minecraft:chat",
            "minecraft:emote_command",
            "minecraft:msg_command_incoming",
            "minecraft:msg_command_outgoing",
            "minecraft:say_command",
            "minecraft:team_msg_command_incoming",
            "minecraft:team_msg_command_outgoing",
        ]
        .iter()
        .filter_map(|name| Self::vanilla(name))
        .collect()
    }

    fn vanilla(name: &str) -> Option<Self> {
        Some(match name {
            "minecraft:chat" => Self::new("chat.type.text", &[SENDER, CONTENT]),
            "minecraft:say_command" => Self::new("chat.type.announcement", &[SENDER, CONTENT]),
            "minecraft:msg_command_incoming" => {
                Self::whisper("commands.message.display.incoming", &[SENDER, CONTENT])
            }
            "minecraft:msg_command_outgoing" => {
                Self::whisper("commands.message.display.outgoing", &[TARGET, CONTENT])
            }
            "minecraft:team_msg_command_incoming" => {
                Self::new("chat.type.team.text", &[TARGET, SENDER, CONTENT])
            }
            "minecraft:team_msg_command_outgoing" => {
                Self::new("chat.type.team.sent", &[TARGET, SENDER, CONTENT])
            }
            "minecraft:emote_command" => Self::new("chat.type.emote", &[SENDER, CONTENT]),
            _ => return None,
        })
    }

    fn from_data(data: &Nbt) -> Option<Self> {
        let chat = data.get("chat")?;
        let key = chat.get("translation_key")?.as_str()?;
        let parameters = match chat.get("parameters") {
            Some(Nbt::List(names)) => names
                .iter()
                .filter_map(|name| match name.as_str()? {
                    "sender" => Some(SENDER),
                    "target" => Some(TARGET),
                    "content" => Some(CONTENT),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let style = chat
            .get("style")
            .map_or(BASE, |style| style_of(style, &BASE));
        Some(Self {
            key: key.into(),
            parameters,
            style,
        })
    }
}

pub fn chat_formats(registry: &Registry) -> Vec<ChatFormat> {
    registry
        .entries
        .iter()
        .take(MAX_CHAT_FORMATS)
        .map(|entry| {
            entry
                .data
                .as_ref()
                .and_then(ChatFormat::from_data)
                .or_else(|| ChatFormat::vanilla(&entry.id))
                .unwrap_or_else(|| ChatFormat::new("chat.type.text", &[SENDER, CONTENT]))
        })
        .collect()
}

fn decorate(
    bound: &ChatTypeBound,
    content: &Nbt,
    lang: &HashMap<String, String>,
    formats: &[ChatFormat],
) -> Vec<FlatSpan> {
    let (key, parameters, base) = match &bound.chat_type {
        ChatTypeHolder::Direct(direct) => (
            direct.chat.translation_key.as_str(),
            direct.chat.parameters.clone(),
            style_of(&direct.chat.style, &BASE),
        ),
        ChatTypeHolder::Registry(id) => {
            match usize::try_from(*id).ok().and_then(|id| formats.get(id)) {
                Some(format) => (
                    format.key.as_str(),
                    format.parameters.clone(),
                    format.style.clone(),
                ),
                None => ("chat.type.text", vec![SENDER, CONTENT], BASE),
            }
        }
    };
    // What has no looks of its own takes those of the chat type, the names too.
    let sender = flatten_within(&bound.name, lang, &base);
    let target = bound.target_name.as_ref();
    let target = target.map(|name| flatten_within(name, lang, &base));
    let content = flatten_within(content, lang, &base);
    let positional = |index: i32| -> &[FlatSpan] {
        match index {
            0 => &sender,
            1 => target.as_deref().unwrap_or_default(),
            _ => &content,
        }
    };
    let args: Vec<&[FlatSpan]> = parameters.iter().map(|&p| positional(p)).collect();
    let mut out = Vec::new();
    match lang.get(key) {
        Some(pattern) => {
            with_text_budget(|| format_translation(pattern, &args, &base, &mut out));
        }
        None => {
            push_piece("<", &base, &mut out);
            for span in &sender {
                push_piece(&span.text, &style_of_span(span), &mut out);
            }
            push_piece("> ", &base, &mut out);
            for span in &content {
                push_piece(&span.text, &style_of_span(span), &mut out);
            }
        }
    }
    out.retain(|span| !span.text.is_empty());
    out
}

/// The number of the next player message. The server counts them all together, from 0 with every
/// Login (also after a new configuration and on the server of a transfer), and the real client
/// leaves with [`ORDER_ERROR`] when one is missing or comes twice. It does not mind the number a
/// message has among those of its sender (`chat_*` in `scenarios/1.21.11-network`).
#[derive(Debug, Default)]
pub struct ChatOrder {
    next: i32,
}

pub const ORDER_ERROR: &str = "Detected a missed or reordered chat message from the server";

impl ChatOrder {
    /// False when the event is a player message out of order.
    pub fn accept(&mut self, event: &PlayEvent) -> bool {
        match event {
            PlayEvent::Joined(_) => self.next = 0,
            PlayEvent::PlayerChat(chat) if chat.global_index != self.next => return false,
            PlayEvent::PlayerChat(_) => self.next = self.next.wrapping_add(1),
            _ => {}
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Send {
    Message(String),
    Command(String),
    TabComplete { id: i32, text: String },
}

impl Send {
    pub fn deliver(&self, sender: &PlaySender) -> Result<(), Error> {
        match self {
            Self::Message(message) => sender.send_chat(message),
            Self::Command(command) => sender.send_command(command),
            Self::TabComplete { id, text } => sender.send(&hud_sb::TabComplete {
                transaction_id: *id,
                text: text.clone(),
            }),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct KeyOutcome {
    pub closed: bool,
    pub send: Option<Send>,
}

/// What the game does after a click on the chat.
#[derive(Debug, Default, PartialEq)]
pub struct ClickOutcome {
    pub send: Option<Send>,
    /// Ask whether to open this address.
    pub ask_url: Option<String>,
    /// Open this address without asking.
    pub open_url: Option<String>,
    /// Ask whether to run this command.
    pub ask_command: Option<(Doubt, String)>,
    pub open_file: Option<PathBuf>,
    pub copy_file: Option<PathBuf>,
    pub custom: Option<CustomClickAction>,
    pub dialog: Option<Nbt>,
}

struct HoverLayout {
    events: Arc<SpanEvents>,
    width: f32,
    lines: Vec<Vec<FlatSpan>>,
}

struct Message {
    spans: Vec<FlatSpan>,
    signature: Option<Box<[u8; SIGNATURE_LEN]>>,
    at: Instant,
    /// A server message (System Chat, Disguised Chat) or one of a player without a signature: its
    /// lines carry the grey tag bar (real frames, oracle runs 52818421797 and 52824022613).
    server: bool,
}

struct Line {
    pieces: Vec<FlatSpan>,
    signature: Option<Box<[u8; SIGNATURE_LEN]>>,
    at: Instant,
    server: bool,
}

struct ActionBar {
    spans: Vec<FlatSpan>,
    /// The same line as the Action bar mod's widget draws it.
    widget: Vec<Span>,
    at: Instant,
    /// The now-playing line of a jukebox runs through the colours.
    colourful: bool,
}

/// The colour of the now-playing line with `left` ticks to go, from twelve frames five ticks apart
/// (`1.21.11-shots-subtitles-screens/10_jukebox`, run 52135612182): saturation 0.7, value 0.6 and a
/// hue of a fiftieth per tick. In its first ten ticks, before the hue comes down to a full
/// turn, the real client shows one bright green, as if green ran over there.
fn now_playing_color(left: f32) -> u32 {
    const HIGH: f32 = 0.6;
    const LOW: f32 = HIGH * (1.0 - 0.7);
    let hue = left / 50.0;
    let level = |v: f32| (v * 255.0) as u32;
    if hue >= 1.0 {
        return (level(HIGH) << 16) | (0xff << 8) | level(LOW);
    }
    let sixth = hue.max(0.0) * 6.0;
    let channel = |shift: f32| {
        let place = (sixth + shift) % 6.0;
        let ramp = (2.0 - (place - 3.0).abs()).clamp(0.0, 1.0);
        level(HIGH - (HIGH - LOW) * ramp)
    };
    (channel(0.0) << 16) | (channel(4.0) << 8) | channel(2.0)
}

impl ActionBar {
    fn new(spans: Vec<FlatSpan>, at: Instant) -> Self {
        let widget = spans
            .iter()
            .map(|span| Span {
                text: span.text.clone(),
                color: rgb(span.color),
                format: Format {
                    bold: span.bold,
                    ..Format::default()
                },
            })
            .collect();
        Self {
            spans,
            widget,
            at,
            colourful: false,
        }
    }

    fn alpha(&self, now: Instant) -> Option<f32> {
        let left = ACTION_BAR_SHOW.saturating_sub(now.saturating_duration_since(self.at));
        let alpha = (left.as_secs_f32() / ACTION_BAR_FADE.as_secs_f32()).min(1.0);
        // Below 8/255 the real client skips the text.
        (alpha * 255.0 > 8.0).then_some(alpha)
    }
}

fn units_of(text: &str) -> usize {
    text.encode_utf16().count()
}

fn char_index_at_units(text: &str, units: usize) -> Option<usize> {
    let mut acc = 0usize;
    for (index, c) in text.chars().enumerate() {
        if acc == units {
            return Some(index);
        }
        acc += c.len_utf16();
    }
    if acc == units {
        Some(text.chars().count())
    } else {
        None
    }
}

fn replace_units(text: &str, start: usize, length: usize, insert: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let Some(from) = char_index_at_units(text, start) else {
        return text.to_string();
    };
    let Some(to) = char_index_at_units(text, start + length) else {
        return text.to_string();
    };
    if from > to {
        return text.to_string();
    }
    let mut out: String = chars[..from].iter().collect();
    out.push_str(insert);
    out.extend(chars[to..].iter());
    out
}

/// What the client knows about the server's commands. A clone shares it all.
#[derive(Clone, Default)]
pub struct Commands {
    tree: Option<Arc<CommandTree>>,
    known: Arc<KnownNames>,
    names: Arc<Names>,
    /// Command Suggestions: the list opens by itself while a command is typed.
    suggest: bool,
}

/// A line that can be a command, with what is offered for it: the chat's, or a command block's.
pub(crate) struct InputState {
    pub(crate) edit: TextEdit,
    opened_at: Instant,
    /// The line is a command also without a slash in front.
    bare: bool,
    /// How many suggestions are shown at once.
    rows: usize,
    list: Option<SuggestList>,
    /// Suggestions that are not shown until Tab asks for them.
    closed: Option<SuggestList>,
    /// The suggestions for a line out of the history. Only the first one's rest is shown.
    recalled: Option<SuggestList>,
    pending: Option<Pending>,
    /// What the command was last read for, with the cursor in characters and `offered`.
    command: Option<(String, usize, bool, CommandLine)>,
    /// There were suggestions for the line, also when Escape closed their list.
    offered: bool,
    /// The suggestions for the line are known, also when there are none: Tab asks no more.
    answered: bool,
    /// The first character shown when the line is wider than the box.
    scroll: usize,
    /// The line is a draft nobody has touched since it came back.
    restored: bool,
}

/// The keys that move the cursor ask for suggestions also when it stays where it is.
fn asks_again(code: KeyCode, ctrl: bool) -> bool {
    use KeyCode::{ArrowLeft, ArrowRight, End, Home};
    matches!(code, ArrowLeft | ArrowRight | End | Home) || (ctrl && code == KeyCode::KeyA)
}

/// A question the server has not answered yet.
struct Pending {
    id: i32,
    line: String,
    /// What the client offers itself.
    offers: Offers,
    place: Place,
}

/// Where the suggestions for a line go.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Open,
    Closed,
    Recalled,
}

impl InputState {
    fn new(edit: TextEdit, now: Instant) -> Self {
        Self {
            edit,
            opened_at: now,
            bare: false,
            rows: CHAT_ROWS,
            list: None,
            closed: None,
            recalled: None,
            pending: None,
            command: None,
            offered: false,
            answered: false,
            scroll: 0,
            restored: false,
        }
    }

    /// The line of a command block.
    pub(crate) fn command_block(edit: TextEdit, rows: usize, now: Instant) -> Self {
        Self {
            bare: true,
            rows,
            ..Self::new(edit, now)
        }
    }

    fn forget_offers(&mut self) {
        self.list = None;
        self.closed = None;
        self.recalled = None;
        self.pending = None;
        self.offered = false;
        self.answered = false;
    }

    pub(crate) fn is_command(&self, line: &str) -> bool {
        self.bare || line.starts_with('/')
    }

    /// Builds the suggestions for the command before the cursor, and returns what the server is
    /// asked for them. `tab` asks also when they do not open by themselves.
    pub(crate) fn suggest(
        &mut self,
        commands: &Commands,
        next_id: &mut i32,
        tab: bool,
    ) -> Option<Send> {
        self.forget_offers();
        // Without Command Suggestions the list waits for Tab, but the server is asked all the same.
        let place = match tab || commands.suggest {
            true => Place::Open,
            false => Place::Closed,
        };
        if commands.tree.is_none() && !tab {
            return None;
        }
        self.complete(commands, next_id, self.edit.before_cursor(), place)
    }

    fn complete(
        &mut self,
        commands: &Commands,
        next_id: &mut i32,
        line: String,
        place: Place,
    ) -> Option<Send> {
        let offers = match &commands.tree {
            Some(tree) if self.bare => tree.bare_offers(&commands.known, &commands.names, &line),
            Some(tree) => tree.offers(&commands.known, &commands.names, &line),
            None => Offers {
                ask: true,
                ..Offers::default()
            },
        };
        if !offers.ask {
            self.offer(&line, offers, place);
            return None;
        }
        let id = *next_id;
        *next_id = id.wrapping_add(1);
        let text = line.clone();
        self.pending = Some(Pending {
            id,
            line,
            offers,
            place,
        });
        Some(Send::TabComplete { id, text })
    }

    pub(crate) fn completions(&mut self, packet: &CommandCompletions) {
        // The answer to an earlier question leaves the last one waiting.
        let Some(pending) = self
            .pending
            .take_if(|pending| pending.id == packet.transaction_id)
        else {
            return;
        };
        if self.edit.before_cursor() != pending.line {
            return;
        }
        let (original, mut offers) = (pending.line, pending.offers);
        if packet.start < 0 || packet.length < 0 {
            return;
        }
        let (start, length) = (packet.start as usize, packet.length as usize);
        let total = units_of(&original);
        if start > total || length > total - start {
            return;
        }
        let (Some(from), Some(to)) = (
            char_index_at_units(&original, start),
            char_index_at_units(&original, start + length),
        ) else {
            return;
        };
        let after = &original[byte_at(&original, to)..];
        let matches = packet.matches.iter().map(|m| format!("{}{after}", m.text));
        offers.add(&original, byte_at(&original, from), matches);
        self.offer(&original, offers.finish(&original), pending.place);
    }

    /// The entries for the line and what they replace, also while their list waits for Tab.
    pub(crate) fn offered(&self) -> Option<(usize, usize, &[String])> {
        let list = self.list.as_ref().or(self.closed.as_ref())?;
        Some((list.start, list.length, &list.items))
    }

    /// The first shown character of a line that is too long for its box.
    pub(crate) fn scrolled(&self) -> usize {
        self.scroll
    }

    /// The commands changed: the line is read again.
    pub(crate) fn forget_reading(&mut self) {
        self.command = None;
    }

    pub(crate) fn list_open(&self) -> bool {
        self.list.is_some()
    }

    /// Whether Tab has something to do with suggestions.
    pub(crate) fn has_list(&self) -> bool {
        self.list.is_some() || self.closed.is_some()
    }

    /// Escape: the list goes away until Tab brings it back.
    pub(crate) fn hide_list(&mut self) {
        if self.list.is_some() {
            self.closed = self.list.take();
        }
    }

    /// Tab: writes the next entry of the list into the line, or brings a hidden list back.
    pub(crate) fn take_next(&mut self, back: bool) {
        if let Some(list) = &mut self.list {
            if list.applied {
                list.select(if back { -1 } else { 1 });
            }
            apply_suggestion(list, &mut self.edit);
        } else if self.closed.is_some() {
            self.list = self.closed.take();
        }
    }

    pub(crate) fn select(&mut self, step: isize) {
        if let Some(list) = &mut self.list {
            list.select(step);
            list.applied = false;
        }
    }

    pub(crate) fn scroll_list(&mut self, rows: isize) {
        if let Some(list) = &mut self.list {
            list.scroll(rows);
        }
    }

    /// A click on the list drawn at `rect`.
    pub(crate) fn take_at(&mut self, rect: [f32; 4], cursor: (f32, f32)) {
        if let Some(list) = &mut self.list {
            let row = ((cursor.1 - rect[1]) / ROW) as usize;
            list.selected = (list.offset + row).min(list.items.len() - 1);
            apply_suggestion(list, &mut self.edit);
        }
    }

    /// The usage or error lines for the command, the one next to the line first.
    pub(crate) fn hints(
        &mut self,
        commands: &Commands,
        lang: &HashMap<String, String>,
    ) -> &[String] {
        self.read_command(commands, lang);
        match &self.command {
            Some((_, _, _, command)) => match &command.hint {
                Some(Hint::Usage { lines, .. } | Hint::Errors(lines)) => lines,
                None => &[],
            },
            None => &[],
        }
    }

    fn offer(&mut self, line: &str, offers: Offers, place: Place) {
        let mut list = word_choices(line, self.edit.text(), offers);
        if let Some(list) = &mut list {
            list.rows = self.rows;
        }
        self.offered = list.is_some();
        self.answered = !matches!(place, Place::Recalled);
        match place {
            Place::Open => self.list = list,
            Place::Closed => self.closed = list,
            Place::Recalled => self.recalled = list,
        }
    }

    /// Reads the line again when it or the cursor changed.
    pub(crate) fn read_command(&mut self, commands: &Commands, lang: &HashMap<String, String>) {
        let Some(tree) = &commands.tree else {
            return;
        };
        let (line, cursor) = (self.edit.text(), self.edit.cursor());
        let offered = self.offered;
        let same = |(text, at, was, _): &(String, usize, bool, CommandLine)| {
            (text, *at, *was) == (&line, cursor, offered)
        };
        if !self.command.as_ref().is_some_and(same) {
            let at = byte_at(&line, cursor);
            let command = if self.is_command(&line) {
                CommandLine::read(tree, &commands.known, &line, at, offered, lang)
            } else {
                CommandLine::default()
            };
            self.command = Some((line, cursor, offered, command));
        }
    }
}

/// Where a line is drawn, and what is offered for it.
pub(crate) struct LinePlace {
    /// The left end of the text and its top.
    pub x: f32,
    pub y: f32,
    pub room: f32,
    /// How far the cursor stands behind the last letter.
    pub gap: f32,
    pub caret: f32,
    /// Where the suggestions and the usage of a word at the left end start.
    pub offers_x: f32,
    pub usage_x: f32,
    pub offers: OffersPlace,
    /// How dark the black behind the suggestions, usages and errors is.
    pub offers_alpha: f32,
}

/// The rows of the suggestions, usages and errors end here or start here. Below a line the
/// suggestions have a top of their own.
#[derive(Clone, Copy)]
pub(crate) enum OffersPlace {
    Above(f32),
    Below { list: f32, lines: f32 },
}

impl OffersPlace {
    /// The top of a list of `rows` suggestions.
    fn top(self, rows: usize) -> f32 {
        match self {
            Self::Above(bottom) => bottom - rows as f32 * ROW,
            Self::Below { list, .. } => list,
        }
    }

    /// The top of the line `row`, counted from the box.
    fn line(self, row: usize) -> f32 {
        match self {
            Self::Above(bottom) => bottom - (row + 1) as f32 * ROW,
            Self::Below { lines, .. } => lines + row as f32 * ROW,
        }
    }
}

/// The first shown character of a line in a box `room` wide and the end of the shown ones. A line
/// that is too long scrolls so far that the cursor stays in the box.
pub(crate) fn shown_part(ui: &mut Ui, edit: &TextEdit, scroll: usize, room: f32) -> (usize, usize) {
    let chars = edit.chars();
    let cursor = edit.cursor().min(chars.len());
    let mut fits = |chars: &mut dyn Iterator<Item = &char>| {
        let mut width = 0.0;
        chars
            .take_while(|c| {
                width += ui.text_width(c.encode_utf8(&mut [0; 4]), TEXT_SIZE, Weight::Regular);
                width <= room
            })
            .count()
    };
    if fits(&mut chars.iter()) == chars.len() {
        return (0, chars.len());
    }
    let earliest = cursor - fits(&mut chars[..cursor].iter().rev());
    let first = scroll.min(cursor).max(earliest);
    (first, first + fits(&mut chars[first..].iter()))
}

impl InputState {
    /// Draws the text, its cursor and the rest of the selected suggestion.
    pub(crate) fn draw_line(&mut self, ui: &mut Ui, place: &LinePlace, focused: bool) {
        let &LinePlace { x, y, .. } = place;
        let count = self.edit.len();
        let cursor_at = self.edit.cursor().min(count);
        let (first, last) = shown_part(ui, &self.edit, self.scroll, place.room);
        self.scroll = first;
        let shown = self.edit.slice(first, last);
        match &self.command {
            // Real frames (`draft_look_on`): a draft is grey and slanted until it is touched.
            _ if self.restored => {
                let draft = FlatSpan {
                    events: None,
                    text: shown,
                    color: COMMAND_WORD,
                    bold: false,
                    marks: MARK_ITALIC,
                    look: None,
                };
                ChatOverlay::draw_piece(ui, x, y, &draft, 1.0);
            }
            Some((line, _, _, command)) if self.is_command(line) => {
                let from = byte_at(line, first);
                let mut pen = x;
                for (part, color) in command_colours(command, line.len()) {
                    let part = part.start.max(from)..part.end.min(from + shown.len());
                    if part.start < part.end {
                        shadowed_text(ui, pen, y, &line[part.clone()], color);
                        pen += ui.text_width(&line[part], TEXT_SIZE, Weight::Regular);
                    }
                }
            }
            _ => shadowed_text(ui, x, y, &shown, INPUT_TEXT),
        }
        let before = self.edit.slice(first, cursor_at);
        let mut cursor_x = x + ui.text_width(&before, TEXT_SIZE, Weight::Regular);
        if cursor_at == count && count > 0 {
            cursor_x += place.gap;
        }
        if focused && text_field::blink(self.opened_at.elapsed().as_millis()) {
            if cursor_at < count {
                ui.rect(cursor_x, y - 1.0, 1.0, place.caret, rgb(INPUT_TEXT), 0.0);
            } else {
                shadowed_text(ui, cursor_x, y, "_", INPUT_TEXT);
            }
        }
        if cursor_at == count
            && let Some(list) = self.list.as_ref().or(self.recalled.as_ref())
        {
            let applied = replace_units(
                &list.original,
                list.start,
                list.length,
                &list.items[list.selected],
            );
            if let Some(rest) = applied.strip_prefix(self.edit.text().as_str()) {
                shadowed_text(ui, cursor_x - place.gap, y, rest, GHOST);
            }
        }
    }

    /// Draws the suggestions, or else the usage or the errors. Returns where the list is; the mouse
    /// selects an entry when it `moved` over it.
    pub(crate) fn draw_offers(
        &mut self,
        ui: &mut Ui,
        place: &LinePlace,
        cursor: (f32, f32),
        moved: bool,
    ) -> Option<[f32; 4]> {
        let width = ui.size().0;
        let (first, count) = (self.scroll, self.edit.len());
        let fill = rgba(0x000000, place.offers_alpha);
        if let Some(list) = &mut self.list {
            let widest = *list.width.get_or_insert_with(|| {
                list.items
                    .iter()
                    .map(|item| ui.text_width(item, TEXT_SIZE, Weight::Regular))
                    .fold(0.0, f32::max)
            });
            let typed = char_index_at_units(&list.original, list.start).unwrap_or(0);
            let before = self.edit.slice(first, typed.clamp(first, count));
            let word_x = place.offers_x + ui.text_width(&before, TEXT_SIZE, Weight::Regular);
            let w = widest.ceil() + 1.0;
            let x = (word_x - 1.0).min(place.offers_x + place.room - w).max(0.0);
            let shown = list.shown();
            let top = place.offers.top(shown);
            let bottom = top + shown as f32 * ROW;
            let rect = [x, top, w, bottom - top];
            if moved && contains(rect, cursor) {
                let row = list.offset + ((cursor.1 - top) / ROW) as usize;
                if row < list.items.len() && row != list.selected {
                    list.selected = row;
                    list.applied = false;
                }
            }
            for row in 0..shown {
                let at = top + row as f32 * ROW;
                ui.rect(x, at, w, ROW, fill, 0.0);
                let index = list.offset + row;
                let colour = if index == list.selected {
                    SELECTED
                } else {
                    UNSELECTED
                };
                shadowed_text(ui, x + 1.0, at + 2.0, &list.items[index], colour);
            }
            if list.items.len() > shown {
                let below = list.items.len() - list.offset - shown;
                for (at, hidden) in [(top - 1.0, list.offset), (bottom, below)] {
                    ui.rect(x, at, w, 1.0, fill, 0.0);
                    if hidden > 0 {
                        for dot in (0..w as u32).step_by(2) {
                            ui.rect(x + dot as f32, at, 1.0, 1.0, rgb(0xffffff), 0.0);
                        }
                    }
                }
            }
            return Some(rect);
        }
        if self.pending.is_some() {
            return None;
        }
        let (line, _, _, command) = self.command.as_ref()?;
        match command.hint.as_ref()? {
            Hint::Errors(lines) => {
                for (row, text) in lines.iter().enumerate() {
                    let top = place.offers.line(row);
                    ui.rect(0.0, top, width, ROW, fill, 0.0);
                    shadowed_text(ui, 0.0, top + 2.0, text, COMMAND_ERROR);
                }
            }
            Hint::Usage { at, lines } => {
                let widest = lines
                    .iter()
                    .map(|text| ui.text_width(text, TEXT_SIZE, Weight::Regular))
                    .fold(0.0, f32::max);
                let before = &line[byte_at(line, first).min(*at)..*at];
                let word_x = place.usage_x + ui.text_width(before, TEXT_SIZE, Weight::Regular);
                let w = widest.ceil() + 2.0;
                let x = (word_x.min(width - widest.ceil()) - 1.0).max(0.0);
                for (row, text) in lines.iter().enumerate() {
                    let top = place.offers.line(row);
                    ui.rect(x, top, w, ROW, fill, 0.0);
                    shadowed_text(ui, x + 1.0, top + 2.0, text, COMMAND_WORD);
                }
            }
        }
        None
    }
}

/// The byte offset of the character `at`, the end of the text for one past it.
fn byte_at(text: &str, at: usize) -> usize {
    text.char_indices()
        .nth(at)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The parts of a command line of `length` bytes, in order, with their colours.
fn command_colours(command: &CommandLine, length: usize) -> Vec<(Range<usize>, u32)> {
    let mut parts = Vec::with_capacity(2 * command.arguments.len() + 2);
    let mut at = 0;
    for (range, number) in &command.arguments {
        parts.push((at..range.start, COMMAND_WORD));
        let color = COMMAND_ARGUMENTS[number % COMMAND_ARGUMENTS.len()];
        parts.push((range.clone(), color));
        at = range.end;
    }
    let wrong = command.wrong_from.unwrap_or(length);
    parts.push((at..wrong, COMMAND_WORD));
    parts.push((wrong..length, COMMAND_WRONG));
    parts
}

/// The list of what fits at the end of `before`, the line's text up to the cursor.
fn word_choices(before: &str, text: String, offers: Offers) -> Option<SuggestList> {
    if offers.items.is_empty() {
        return None;
    }
    let start = units_of(&before[..offers.start]);
    let length = units_of(&before[offers.start..]);
    Some(SuggestList::new(text, start, length, offers.items)).filter(SuggestList::offers)
}

/// What Enter sends. Several spaces in a row go out as one, and a slash alone is an empty command
/// (`typed_spaces` in `scenarios/1.21.11-network/typed.json`).
fn submit_line(history: &mut ChatHistory, input: &InputState) -> Option<Send> {
    let text = input.edit.text();
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    history.push(text);
    chat_line(text)
}

/// The packet of a line of chat or of a command.
pub fn chat_line(text: &str) -> Option<Send> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut line = String::with_capacity(text.len());
    for word in text.split(' ').filter(|word| !word.is_empty()) {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    Some(match line.strip_prefix('/') {
        Some(command) => Send::Command(command.to_owned()),
        None => Send::Message(line),
    })
}

/// Online names and the server's additions that start with the word before the cursor.
fn word_list(players: &[String], custom: &[String], input: &InputState) -> Option<SuggestList> {
    let before = input.edit.before_cursor();
    let word_start = before.rfind(' ').map_or(0, |at| at + 1);
    let word = &before[word_start..];
    let lower = word.to_lowercase();
    let mut matches: Vec<String> = players
        .iter()
        .chain(custom)
        .filter(|entry| entry.to_lowercase().starts_with(&lower))
        .cloned()
        .collect();
    matches.sort_by_key(|entry| entry.to_lowercase());
    matches.dedup();
    (!matches.is_empty())
        .then(|| {
            let start = units_of(&before[..word_start]);
            SuggestList::new(input.edit.text(), start, units_of(word), matches)
        })
        .filter(SuggestList::offers)
}

/// Writes the selected entry into the line.
fn apply_suggestion(list: &mut SuggestList, edit: &mut TextEdit) {
    let item = &list.items[list.selected];
    let text = replace_units(&list.original, list.start, list.length, item);
    let end = list.start + units_of(item);
    edit.set(&text);
    let cursor = char_index_at_units(&text, end).unwrap_or(edit.len());
    edit.place_cursor(cursor, false);
    list.applied = true;
}

/// The Chat Settings that change how the overlay looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChatLook {
    pub visibility: ChatVisibility,
    /// Multiplies the text alpha (vanilla: opacity * 0.9 + 0.1).
    pub text_alpha: f32,
    pub background_alpha: f32,
    /// The opacity of the box behind the action bar, when Background For Chat Only is off.
    pub backdrop: Option<f32>,
    pub line_height: f32,
    pub width: f32,
    pub lines_open: usize,
    pub lines_closed: usize,
    /// Chat Text Size (0 to 1): the whole chat is drawn at this scale.
    pub scale: f32,
    /// Chat Delay: how long a new message waits before it shows.
    pub delay: Duration,
    /// Command Suggestions: the list opens by itself while a command is typed.
    pub suggest: bool,
    /// Save Unsent Chats: Escape keeps the line for the next time.
    pub keep_drafts: bool,
    /// Only Show Secure Chat: other players' messages without a valid signature stay away.
    pub only_secure: bool,
    pub links: bool,
    pub links_prompt: bool,
}

impl Default for ChatLook {
    fn default() -> Self {
        Self {
            visibility: ChatVisibility::Shown,
            suggest: true,
            keep_drafts: false,
            only_secure: false,
            links: true,
            links_prompt: true,
            text_alpha: 1.0,
            background_alpha: 0.5,
            backdrop: None,
            line_height: LINE,
            width: WRAP_WIDTH + 4.0,
            lines_open: MAX_VISIBLE_OPEN,
            lines_closed: MAX_VISIBLE_CLOSED,
            scale: 1.0,
            delay: Duration::ZERO,
        }
    }
}

impl ChatLook {
    pub fn from_options(options: &GameOptions) -> Self {
        use crate::v774_settings::Setting;
        // A whole number of GUI pixels: at spacing 50 % the real rows are 13 apart, not 13.5
        // (oracle `47_chat_look`, rows 26 px apart at GUI scale 2).
        let line_height = (LINE * (1.0 + options.modern.get(Setting::ChatLineSpacing))).floor();
        let lines =
            |fraction: f32| ((fraction * 160.0 + 20.0) / line_height).floor().max(1.0) as usize;
        Self {
            visibility: options.chat_visibility,
            suggest: options.modern.on(Setting::AutoSuggestions),
            keep_drafts: options.modern.on(Setting::SaveChatDrafts),
            only_secure: options.modern.on(Setting::OnlyShowSecureChat),
            links: options.chat_links,
            links_prompt: options.chat_links_prompt,
            text_alpha: options.chat_opacity * 0.9 + 0.1,
            background_alpha: options.modern.get(Setting::TextBackgroundOpacity),
            backdrop: (!options.modern.on(Setting::BackgroundForChatOnly))
                .then(|| options.modern.get(Setting::TextBackgroundOpacity)),
            line_height,
            width: (options.chat_width * 280.0 + 40.0).floor(),
            lines_open: lines(options.chat_height_focused).min(MAX_LINES),
            lines_closed: lines(options.chat_height_unfocused).min(MAX_LINES),
            scale: if options.chat_scale.is_finite() {
                options.chat_scale.clamp(0.0, 1.0)
            } else {
                1.0
            },
            delay: Duration::from_secs_f32(
                Some(options.modern.get(Setting::ChatDelay))
                    .filter(|v| v.is_finite())
                    .map_or(0.0, |v| v.clamp(0.0, 6.0)),
            ),
        }
    }
}

/// The scrollbar's height and its gap above the chat's bottom, in chat pixels, for `shown` of
/// `total` rows of `pitch` pixels scrolled `up` rows.
fn scrollbar(total: usize, shown: usize, up: usize, pitch: usize) -> (f32, f32) {
    let visible = shown * pitch;
    let height = visible * visible / (total * pitch).max(1);
    let lift = up * visible / total.max(1);
    (height as f32, lift as f32)
}

/// A rectangle of the scaled chat, with its edges on whole screen pixels.
fn scaled_rect(ui: &mut Ui, scale: f32, (x, y, w, h): (f32, f32, f32, f32), color: Color) {
    let pixels = ui.scale();
    let snap = |v: f32| (v * scale * pixels + 0.5).floor() / pixels;
    let (left, top) = (snap(x), snap(y));
    ui.rect(left, top, snap(x + w) - left, snap(y + h) - top, color, 0.0);
}

fn push_bounded(queue: &mut VecDeque<Message>, message: Message) {
    queue.push_back(message);
    while queue.len() > MAX_MESSAGES {
        queue.pop_front();
    }
}

pub struct ChatOverlay {
    look: ChatLook,
    lang: HashMap<String, String>,
    formats: Vec<ChatFormat>,
    /// The server's enforces-secure-chat flag (Login packet): an unsigned player message then
    /// shows the validation error instead of its text, as the real client does.
    enforce_secure_chat: bool,
    own: Option<u128>,
    /// The player, in a world of their own. There the real game signs their lines; ours cannot, but
    /// nobody else can have written them.
    host: Option<u128>,
    /// Players with a chat session (a profile key): only their signatures can be verified, so
    /// only their messages can be deleted by signature.
    sessions: std::collections::HashSet<u128>,
    messages: VecDeque<Message>,
    /// Player and disguised messages waiting for Chat Delay.
    delayed: VecDeque<Message>,
    last_delayed_shown: Option<Instant>,
    queue_label: Option<(usize, FlatSpan)>,
    /// Where the pending row was drawn on the open chat, in screen units.
    queue_rect: Option<[f32; 4]>,
    lines: VecDeque<Line>,
    /// How many rows the open chat is scrolled up from the newest, and whether rows arrived
    /// while it was (the scrollbar then turns red).
    scrolled: usize,
    unseen: bool,
    action_bar: Option<ActionBar>,
    input: Option<InputState>,
    history: ChatHistory,
    clipboard: SystemClipboard,
    next_completion_id: i32,
    commands: Commands,
    requests: VecDeque<Send>,
    /// The suggestion list's rows on screen, and where the cursor was last drawn.
    list_rect: Option<[f32; 4]>,
    cursor: (f32, f32),
    suggestions: Vec<String>,
    hover: Option<Arc<SpanEvents>>,
    hover_layout: Option<HoverLayout>,
    /// The line left in the box when the chat was closed.
    draft: String,
    /// Where the box was drawn.
    input_rect: Option<[f32; 4]>,
    /// The Action bar mod draws the line, at the player's place.
    action_bar_moved: bool,
    /// The Chat mod's look and whether the Titles mod shows the action bar.
    style: ChatStyle,
    action_bar_shown: bool,
    /// The newest message's text, its rows, how often it came and when, for Stack Messages.
    repeat: Option<Repeat>,
    newest: Option<Instant>,
}

struct Repeat {
    spans: Vec<FlatSpan>,
    rows: usize,
    count: u32,
    at: Instant,
}

impl ChatOverlay {
    pub fn new(lang: HashMap<String, String>) -> Self {
        Self {
            look: ChatLook::default(),
            lang,
            formats: Vec::new(),
            enforce_secure_chat: false,
            own: None,
            host: None,
            sessions: std::collections::HashSet::new(),
            messages: VecDeque::new(),
            delayed: VecDeque::new(),
            last_delayed_shown: None,
            queue_label: None,
            queue_rect: None,
            lines: VecDeque::new(),
            scrolled: 0,
            unseen: false,
            action_bar: None,
            input: None,
            history: ChatHistory::default(),
            clipboard: SystemClipboard::new(),
            next_completion_id: 0,
            commands: Commands {
                suggest: ChatLook::default().suggest,
                ..Commands::default()
            },
            requests: VecDeque::new(),
            list_rect: None,
            cursor: (0.0, 0.0),
            suggestions: Vec::new(),
            hover: None,
            hover_layout: None,
            draft: String::new(),
            input_rect: None,
            action_bar_moved: false,
            style: ChatStyle::default(),
            action_bar_shown: true,
            repeat: None,
            newest: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.input.is_some()
    }

    /// The language table chat components are translated with.
    pub fn lang(&self) -> &HashMap<String, String> {
        &self.lang
    }

    pub fn set_look(&mut self, look: ChatLook) {
        self.look = look;
        self.commands.suggest = look.suggest;
    }

    pub fn set_language(&mut self, lang: HashMap<String, String>) {
        self.lang = lang;
    }

    pub fn set_enforce_secure_chat(&mut self, enforce: bool) {
        self.enforce_secure_chat = enforce;
    }

    /// Who plays, and whether the world is their own.
    pub fn set_player(&mut self, own: Option<u128>, hosts: bool) {
        self.own = own;
        self.host = own.filter(|_| hosts);
    }

    /// A Player Info Update gave (or took) this player's chat session.
    pub fn set_chat_session(&mut self, player: u128, has_session: bool) {
        if has_session {
            self.sessions.insert(player);
        } else {
            self.sessions.remove(&player);
        }
    }

    pub fn set_chat_formats(&mut self, formats: Vec<ChatFormat>) {
        self.formats = formats;
    }

    /// A system message or a line from the client itself: Chat Delay never holds these.
    fn push_now(&mut self, spans: Vec<FlatSpan>, server: bool, now: Instant) {
        push_bounded(
            &mut self.messages,
            Message {
                spans,
                signature: None,
                at: now,
                server,
            },
        );
    }

    /// Player and disguised messages show at most one per Chat Delay; the rest wait in order and
    /// the fade of each starts when it shows (real frames, scenarios `1.21.11-shots-chat-delay`).
    fn push_delayed(
        &mut self,
        spans: Vec<FlatSpan>,
        signature: Option<Box<[u8; SIGNATURE_LEN]>>,
        server: bool,
        now: Instant,
    ) {
        if spans.is_empty() {
            return;
        }
        push_bounded(
            &mut self.delayed,
            Message {
                spans,
                signature,
                at: now,
                server,
            },
        );
        self.release_delayed(now);
    }

    fn release_delayed(&mut self, now: Instant) {
        while !self.delayed.is_empty() {
            let waiting = !self.look.delay.is_zero()
                && self
                    .last_delayed_shown
                    .is_some_and(|last| now < last + self.look.delay);
            if waiting {
                break;
            }
            self.show_next_delayed(now);
        }
    }

    fn show_next_delayed(&mut self, now: Instant) {
        let Some(mut message) = self.delayed.pop_front() else {
            return;
        };
        message.at = now;
        self.last_delayed_shown = Some(now);
        push_bounded(&mut self.messages, message);
    }

    pub fn system(&mut self, content: &Nbt, action_bar: bool, now: Instant) {
        let spans = flatten(content, &self.lang);
        if spans.is_empty() {
            return;
        }
        if action_bar {
            self.action_bar = Some(ActionBar::new(spans, now));
        } else {
            self.push_now(spans, true, now);
        }
    }

    /// A line from the client itself (screenshot saved and the like), in white.
    pub fn local_message(&mut self, text: &str, now: Instant) {
        self.push_now(
            vec![FlatSpan {
                events: None,
                text: text.to_string(),
                color: 0xffffff,
                bold: false,
                marks: 0,
                look: None,
            }],
            false,
            now,
        );
    }

    pub fn screenshot_notice(&mut self, notice: &str, now: Instant) {
        let mut chars = notice.chars();
        let (color, text) = match (chars.next(), chars.next()) {
            (Some('\u{a7}'), Some('a')) => (0x55ff55, chars.as_str()),
            (Some('\u{a7}'), Some('c')) => (0xff5555, chars.as_str()),
            (Some('\u{a7}'), Some('7')) => (0xaaaaaa, chars.as_str()),
            _ => (WHITE, notice),
        };
        let span = FlatSpan {
            events: None,
            text: text.to_string(),
            color,
            bold: false,
            marks: 0,
            look: None,
        };
        self.push_now(vec![span], false, now);
    }

    /// The line that says a screenshot was saved: the file name underlined, a click
    /// opens the file. `copy` adds a button that puts the image on the clipboard.
    pub fn screenshot_saved(&mut self, path: &Path, copy: bool, now: Instant) {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy();
        let template = self.lang.get("screenshot.success");
        let template = template.map_or("Saved screenshot as %s", String::as_str);
        let (before, after) = template.split_once("%s").unwrap_or((template, ""));
        let events = Arc::new(SpanEvents {
            click: Some(ClickEvent::OpenFile(path.to_path_buf())),
            hover: None,
            insertion: None,
        });
        let plain = |text: &str| FlatSpan {
            text: text.to_string(),
            color: WHITE,
            bold: false,
            marks: 0,
            events: None,
            look: None,
        };
        let mut link = plain(&name);
        link.marks = MARK_UNDERLINE;
        link.events = Some(events);
        let mut spans = vec![plain(before), link, plain(after)];
        if copy {
            let action = screenshot_actions::Action::Copy;
            let gray = |text: &str| FlatSpan {
                color: 0xaaaaaa,
                ..plain(text)
            };
            let mut button = plain(action.label());
            button.color = action.color();
            button.events = Some(Arc::new(SpanEvents {
                click: Some(ClickEvent::CopyScreenshot(path.to_path_buf())),
                hover: Some(HoverEvent {
                    lines: vec![vec![plain(action.hover())]],
                    item: None,
                }),
                insertion: None,
            }));
            spans.extend([plain(" "), gray("["), button, gray("]")]);
        }
        spans.retain(|span| !span.text.is_empty());
        self.push_now(spans, false, now);
    }

    /// The line that says the own world is open to the network (real frames `lan_start-started` and, with the
    /// tooltip over the port, `lan_chat-over_port`). The tooltip says that a click copies the port.
    pub fn world_opened(&mut self, port: u16, now: Instant) {
        let port = port.to_string();
        let translated = |key: &str, english: &'static str| {
            let text = self.lang.get(key);
            text.map_or_else(|| english.to_owned(), String::clone)
        };
        let template = translated("commands.publish.started", "Local game hosted on port %s");
        let (before, after) = template.split_once("%s").unwrap_or((&template, ""));
        let plain = |text: String| FlatSpan {
            text,
            color: WHITE,
            bold: false,
            marks: 0,
            events: None,
            look: None,
        };
        let hover = translated("chat.copy.click", "Click to Copy to Clipboard");
        let mut number = plain(port.clone());
        number.color = 0x55ff55;
        number.events = Some(Arc::new(SpanEvents {
            click: Some(ClickEvent::CopyToClipboard(port.clone())),
            hover: Some(HoverEvent {
                lines: vec![vec![plain(hover)]],
                item: None,
            }),
            insertion: Some(port),
        }));
        let spans = vec![
            plain(format!("{before}[")),
            number,
            plain(format!("]{after}")),
        ];
        self.push_now(spans, true, now);
    }

    /// The "[Debug]:" line of an F3 combination; `key` is its text in the language file.
    pub fn debug_feedback(&mut self, key: &str, warning: bool, now: Instant) {
        let span = |text: String, color: u32, bold: bool| FlatSpan {
            events: None,
            text,
            color,
            bold,
            marks: 0,
            look: None,
        };
        let translated = |key: &str| self.lang.get(key).map_or(key, String::as_str).to_string();
        let prefix = if warning { 0xff5555 } else { 0xffff55 };
        let spans = vec![
            span(translated("debug.prefix"), prefix, true),
            span(format!(" {}", translated(key)), 0xffffff, false),
        ];
        self.push_now(spans, false, now);
    }

    /// F3+D: forgets the messages, not what was typed.
    pub fn clear_messages(&mut self) {
        self.messages.clear();
        self.lines.clear();
        self.delayed.clear();
    }

    pub fn copy(&mut self, text: &str) {
        self.clipboard.set(text);
    }

    pub fn player_chat(&mut self, chat: &PlayerChat, now: Instant) {
        if chat.filter_mask == FilterMask::FullyFiltered
            || self.look.visibility != ChatVisibility::Shown
        {
            return;
        }
        let unsigned = chat.signature.is_none();
        let verified = self.sessions.contains(&chat.sender) && !unsigned;
        if self.look.only_secure
            && self.own != Some(chat.sender)
            && (!verified || chat.unsigned_content.is_some())
        {
            return;
        }
        let content = if self.enforce_secure_chat && unsigned {
            Nbt::Compound(vec![
                (
                    "translate".into(),
                    Nbt::String("chat.validation_error".into()),
                ),
                (
                    "fallback".into(),
                    Nbt::String("Chat validation error".into()),
                ),
                ("color".into(), Nbt::String("red".into())),
                ("italic".into(), Nbt::Byte(1)),
            ])
        } else {
            match &chat.unsigned_content {
                Some(component) => component.clone(),
                None => Nbt::String(chat.plain_message.clone()),
            }
        };
        let spans = decorate(&chat.chat_type, &content, &self.lang, &self.formats);
        let signature = chat.signature.clone().filter(|_| verified);
        let marked = unsigned && !self.enforce_secure_chat && self.host != Some(chat.sender);
        self.push_delayed(spans, signature, marked, now);
    }

    pub fn delete(&mut self, packet: &DeleteChat) {
        let PackedSignature::Full(signature) = &packet.signature else {
            return;
        };
        let marker = self.deleted_marker();
        let matches =
            |stored: &Option<Box<[u8; SIGNATURE_LEN]>>| stored.as_ref() == Some(signature);
        for message in self.messages.iter_mut().chain(&mut self.delayed) {
            if matches(&message.signature) {
                message.spans.clone_from(&marker);
            }
        }
        let mut replaced = false;
        self.lines.retain_mut(|line| {
            if !matches(&line.signature) {
                return true;
            }
            if replaced {
                return false;
            }
            replaced = true;
            line.pieces.clone_from(&marker);
            true
        });
    }

    fn deleted_marker(&self) -> Vec<FlatSpan> {
        let text = self
            .lang
            .get(DELETED_KEY)
            .map_or(DELETED_TEXT, String::as_str);
        vec![FlatSpan {
            events: None,
            text: text.into(),
            color: GRAY,
            bold: false,
            marks: 0,
            look: None,
        }]
    }

    pub fn disguised(&mut self, chat: &DisguisedChat, now: Instant) {
        if self.look.visibility != ChatVisibility::Shown {
            return;
        }
        let spans = decorate(&chat.chat_type, &chat.message, &self.lang, &self.formats);
        self.push_delayed(spans, None, true, now);
    }

    pub fn set_action_bar_moved(&mut self, moved: bool) {
        self.action_bar_moved = moved;
    }

    pub fn set_style(&mut self, style: ChatStyle, action_bar_shown: bool) {
        self.style = style;
        self.action_bar_shown = action_bar_shown;
    }

    /// The action bar line still showing, for the Action bar mod's widget.
    pub fn action_line(&self, now: Instant) -> Option<ActionLine<'_>> {
        let bar = self.action_bar.as_ref()?;
        Some(ActionLine {
            spans: &bar.widget,
            alpha: bar.alpha(now)?,
        })
    }

    pub fn set_action_bar(&mut self, text: &Nbt, now: Instant) {
        let mut spans = flatten(text, &self.lang);
        mask_nick(&mut spans);
        if !spans.is_empty() {
            self.action_bar = Some(ActionBar::new(spans, now));
        }
    }

    /// The line of a record that starts to play.
    pub fn set_now_playing(&mut self, text: &Nbt, now: Instant) {
        self.set_action_bar(text, now);
        if let Some(bar) = &mut self.action_bar {
            bar.colourful = true;
        }
    }

    /// The player left the server or is configured again. The lines stay
    /// (`state_reconfigure` in `scenarios/1.21.11-network`).
    pub fn leave_server(&mut self) {
        self.action_bar = None;
        self.suggestions.clear();
    }

    pub fn chat_suggestions(&mut self, packet: &ChatSuggestions) {
        match packet.action {
            CHAT_SUGGESTION_SET => {
                self.suggestions = packet.entries.clone();
            }
            CHAT_SUGGESTION_ADD => {
                for entry in &packet.entries {
                    if !self.suggestions.contains(entry) {
                        self.suggestions.push(entry.clone());
                    }
                }
            }
            CHAT_SUGGESTION_REMOVE => {
                self.suggestions
                    .retain(|entry| !packet.entries.contains(entry));
            }
            _ => {}
        }
        self.suggestions.truncate(MAX_SERVER_SUGGESTIONS);
    }

    pub fn completions(&mut self, packet: &CommandCompletions) {
        if let Some(input) = &mut self.input {
            input.completions(packet);
        }
    }

    /// What is known about the server's commands, for another box than the chat's.
    pub fn commands(&self) -> Commands {
        self.commands.clone()
    }

    pub fn set_commands(
        &mut self,
        nodes: Vec<CommandNode>,
        root: i32,
        lookups: &RegistryLookups,
        blocks: &BlockRegistry,
    ) {
        self.commands.known = Arc::new(KnownNames::new(&nodes, lookups));
        let names = Arc::make_mut(&mut self.commands.names);
        names.read(&nodes, lookups);
        if names.properties.is_empty() {
            names.properties = Arc::new(block_properties(blocks));
        }
        if let Some(input) = &mut self.input {
            input.forget_reading();
        }
        self.commands.tree = Some(Arc::new(CommandTree::new(nodes, root)));
    }

    pub fn set_players(&mut self, names: Vec<String>) {
        Arc::make_mut(&mut self.commands.names).players = names;
    }

    pub fn set_teams(&mut self, names: Vec<String>) {
        Arc::make_mut(&mut self.commands.names).teams = names;
    }

    /// The dimensions of the server, from the join packet.
    pub fn set_levels(&mut self, names: Vec<String>) {
        Arc::make_mut(&mut self.commands.names).levels = names;
    }

    /// The line in the open box, for replays.
    #[doc(hidden)]
    pub fn typed(&self) -> Option<String> {
        self.input.as_ref().map(|input| input.edit.text())
    }

    /// The entries offered for the typed line and what they replace, in UTF-16 units, also while
    /// their list waits for Tab.
    pub fn offered(&self) -> Option<(usize, usize, &[String])> {
        self.input.as_ref()?.offered()
    }

    /// The usage or error lines for the typed command, the lowest first.
    pub fn hints(&mut self) -> Vec<String> {
        match &mut self.input {
            Some(input) => input.hints(&self.commands, &self.lang).to_vec(),
            None => Vec::new(),
        }
    }

    /// The suggestion request the last edit asks for.
    pub fn take_request(&mut self) -> Option<Send> {
        self.requests.pop_front()
    }

    /// The shot harness's server does not answer the request, so nothing waits for it.
    #[cfg(feature = "dev")]
    pub fn drop_request(&mut self) {
        self.requests.clear();
        if let Some(input) = &mut self.input {
            input.pending = None;
        }
    }

    /// Builds the suggestions for what stands before the cursor. `tab` asks for them even when
    /// they do not open by themselves.
    fn suggest(&mut self, tab: bool) {
        let Some(input) = &mut self.input else {
            return;
        };
        let before = input.edit.before_cursor();
        if !before.starts_with('/') {
            input.forget_offers();
            if tab && !before.is_empty() {
                input.list = word_list(&self.commands.names.players, &self.suggestions, input);
            }
            return;
        }
        let asked = input.suggest(&self.commands, &mut self.next_completion_id, tab);
        self.requests.extend(asked);
    }

    /// A line out of the history opens no list, but the rest of its first suggestion stands after
    /// it (`1.21.11-shots-suggest`, oracle run 51062826608, frame `history_partial`).
    fn recall(&mut self) {
        let Some(input) = &mut self.input else {
            return;
        };
        input.forget_offers();
        let before = input.edit.before_cursor();
        if before.starts_with('/') && self.commands.tree.is_some() {
            // The real client asks twice for such a line (`13_keys`).
            for _ in 0..2 {
                let next = &mut self.next_completion_id;
                let asked = input.complete(&self.commands, next, before.clone(), Place::Recalled);
                if asked.is_none() {
                    break;
                }
                self.requests.extend(asked);
            }
        }
    }

    /// Opens or closes the input from the dev shot harness; does nothing when it already is so.
    #[cfg(feature = "dev")]
    pub fn hold_open(&mut self, open: bool, now: Instant) {
        if open && self.input.is_none() {
            self.open("", now);
        } else if !open {
            self.put_away();
        }
    }

    fn closed_with(&mut self, draft: String) {
        self.draft = draft;
        self.input = None;
        self.hover = None;
        self.scrolled = 0;
        self.unseen = false;
        self.requests.clear();
        self.list_rect = None;
        self.input_rect = None;
    }

    /// Opens the box with the draft, if there is one. The command key only takes a draft that is a
    /// command (`draft_slash_*`).
    pub fn open(&mut self, prefix: &str, now: Instant) {
        let mut edit = TextEdit::new(MAX_CHAT_MESSAGE_CHARS);
        let fits = prefix.is_empty() || prefix == "/" && self.draft.starts_with('/');
        let restored = fits && !self.draft.is_empty();
        edit.insert(if restored { &self.draft } else { prefix });
        self.history.reset();
        self.input = Some(InputState {
            restored,
            ..InputState::new(edit, now)
        });
        self.suggest(false);
    }

    /// Closes the box when nothing is typed in it.
    pub fn close_empty(&mut self) {
        let empty = |input: &InputState| input.edit.text().is_empty();
        if self.input.as_ref().is_some_and(empty) {
            let _ = self.key(KeyCode::Escape, None, false, false, false);
        }
    }

    /// Something else than the player closes the chat: what was typed is there again the next time
    /// it opens, whatever Save Unsent Chats says (`04_close_chat` and `20_chat_then_chest` in
    /// `1.21.11-screens-closed`, `draft_opened_over_*` in `1.21.11-chat-drafts`).
    pub fn put_away(&mut self) {
        if let Some(input) = self.input.take() {
            self.closed_with(input.edit.text());
        }
    }

    /// Wheel notches on the open chat, up positive: seven rows a notch, one with Shift.
    pub fn wheel(&mut self, notches: i32, shift: bool) {
        if let Some(rect) = self.list_rect
            && contains(rect, self.cursor)
            && let Some(input) = self.input.as_mut().filter(|input| input.list_open())
        {
            input.scroll_list(-notches.signum() as isize);
            return;
        }
        let step = if shift { 1 } else { SCROLL_ROWS };
        self.scroll_rows(notches.signum() * step);
    }

    fn scroll_rows(&mut self, rows: i32) {
        if self.input.is_none() {
            return;
        }
        let most = self.lines.len().saturating_sub(self.look.lines_open);
        self.scrolled = self.scrolled.saturating_add_signed(rows as isize).min(most);
        if self.scrolled == 0 {
            self.unseen = false;
        }
    }

    pub fn key(
        &mut self,
        code: KeyCode,
        text: Option<&str>,
        ctrl: bool,
        shift: bool,
        repeat: bool,
    ) -> KeyOutcome {
        let Some(input) = &mut self.input else {
            return KeyOutcome::default();
        };
        let mut outcome = KeyOutcome::default();
        let mut close = false;
        let before = (input.edit.text(), input.edit.cursor());
        let mut recompute = true;
        let mut reopen = false;
        let mut recalled = false;
        let mut paged = 0;
        match code {
            KeyCode::Escape if !repeat && input.list.is_some() => {
                input.hide_list();
                recompute = false;
            }
            KeyCode::Escape if !repeat => {
                outcome.closed = true;
                close = true;
            }
            KeyCode::Enter | KeyCode::NumpadEnter if !repeat => {
                outcome.send = submit_line(&mut self.history, input);
                outcome.closed = true;
                close = true;
            }
            KeyCode::Tab if !repeat => {
                recompute = false;
                if input.has_list() {
                    input.take_next(shift);
                } else if !input.answered {
                    reopen = true;
                }
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                let page = self.look.lines_open.saturating_sub(1) as i32;
                paged = if code == KeyCode::PageUp { page } else { -page };
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown if input.list.is_some() => {
                recompute = false;
                input.select(if code == KeyCode::ArrowUp { -1 } else { 1 });
            }
            KeyCode::ArrowUp if !repeat => {
                recompute = false;
                let current = input.edit.text();
                if let Some(older) = self.history.older(&current) {
                    let older = older.to_string();
                    input.edit.set(&older);
                    input.edit.end(false);
                    recalled = true;
                }
            }
            KeyCode::ArrowDown if !repeat => {
                recompute = false;
                if let Some(newer) = self.history.newer() {
                    let newer = newer.to_string();
                    input.edit.set(&newer);
                    input.edit.end(false);
                    recalled = true;
                }
            }
            _ => {
                if let Some(edit_key) = text_field::edit_key(code, ctrl) {
                    input.edit.apply(edit_key, ctrl, shift, &mut self.clipboard);
                } else if code == KeyCode::Backspace && input.restored {
                    // Nothing of a draft stays when it was not touched before (`draft_again_back_on`).
                    input.edit.set("");
                } else if code == KeyCode::Backspace {
                    input.edit.backspace(ctrl);
                } else if let Some(typed) = text {
                    input.edit.insert(typed);
                }
            }
        }
        if asks_again(code, ctrl) || input.edit.text() != before.0 {
            input.restored = false;
        }
        if close {
            // Escape keeps the line only with Save Unsent Chats, sending never (`draft_escape_*`,
            // `draft_send_*`).
            let kept = code == KeyCode::Escape && self.look.keep_drafts;
            let draft = if kept {
                input.edit.text()
            } else {
                String::new()
            };
            self.closed_with(draft);
        } else if recompute
            && let Some(input) = &mut self.input
            && ((input.edit.text(), input.edit.cursor()) != before || asks_again(code, ctrl))
        {
            self.suggest(false);
        }
        if reopen {
            self.suggest(true);
        }
        if recalled {
            self.recall();
        }
        self.scroll_rows(paged);
        outcome
    }

    /// A left click at `cursor` (screen units) on the open chat: the click event of the text
    /// under the cursor as of the last drawn frame. With `shift` held that text's insertion goes into the box instead,
    /// and its click event does not run even without one (real run 51207127476).
    pub fn press(&mut self, cursor: (f32, f32), shift: bool) -> ClickOutcome {
        let mut outcome = ClickOutcome::default();
        if self.input.is_none() {
            return outcome;
        }
        if self.queue_rect.is_some_and(|rect| contains(rect, cursor)) {
            self.show_next_delayed(Instant::now());
            return outcome;
        }
        if let Some(rect) = self.list_rect
            && contains(rect, cursor)
            && let Some(input) = self.input.as_mut().filter(|input| input.list_open())
        {
            input.take_at(rect, cursor);
            input.restored = false;
            return outcome;
        }
        if self.input_rect.is_some_and(|rect| contains(rect, cursor))
            && let Some(input) = &mut self.input
        {
            input.restored = false;
        }
        let Some(events) = self.hover.clone() else {
            return outcome;
        };
        if shift {
            if let Some(text) = events.insertion.as_deref().filter(|text| !text.is_empty())
                && let Some(input) = &mut self.input
            {
                input.edit.insert(text);
                input.restored = false;
                self.suggest(false);
            }
            return outcome;
        }
        match events.click.as_ref() {
            Some(ClickEvent::OpenUrl(url)) if crate::links::is_allowed(url) => {
                if self.look.links {
                    if self.look.links_prompt {
                        outcome.ask_url = Some(url.clone());
                    } else {
                        outcome.open_url = Some(url.clone());
                    }
                }
            }
            Some(ClickEvent::RunCommand(command)) => {
                let command = command.strip_prefix('/').unwrap_or(command).to_owned();
                match self.doubt(&command) {
                    Some(doubt) => outcome.ask_command = Some((doubt, command)),
                    None => outcome.send = Some(Send::Command(command)),
                }
            }
            Some(ClickEvent::SuggestCommand(text)) => {
                if let Some(input) = &mut self.input {
                    input.edit.set(text);
                    input.edit.end(false);
                    self.suggest(false);
                }
            }
            Some(ClickEvent::CopyToClipboard(text)) => self.clipboard.set(text),
            Some(ClickEvent::OpenUrl(url)) => {
                log::warn!("refusing to open {}", mako_auth::redact(url));
            }
            Some(ClickEvent::OpenFile(path)) => outcome.open_file = Some(path.clone()),
            Some(ClickEvent::CopyScreenshot(path)) => outcome.copy_file = Some(path.clone()),
            Some(ClickEvent::Custom { id, payload }) => {
                outcome.custom = Some(CustomClickAction {
                    id: id.clone(),
                    payload: payload.clone(),
                });
            }
            Some(ClickEvent::ShowDialog(dialog)) => outcome.dialog = Some(dialog.clone()),
            Some(ClickEvent::ChangePage(_)) | None => {}
        }
        outcome
    }

    /// What the real client asks before it runs this command for a click, if anything.
    pub fn doubt(&self, command: &str) -> Option<Doubt> {
        // Without a command tree every command is an unknown one (`no_tree_*` in
        // `scenarios/1.21.11-network/camera_more.json`).
        match &self.commands.tree {
            Some(tree) => tree.doubt(&self.commands.known, command),
            None => Some(Doubt::Unknown),
        }
    }

    fn wrap(&mut self, ui: &mut Ui, now: Instant) {
        let scale = self.look.scale.max(MIN_SCALE);
        self.release_delayed(now);
        while let Some(message) = self.messages.pop_front() {
            let (spans, repeats, stacked) = self.styled(&message);
            self.newest = Some(message.at);
            let mut rows = 0;
            for pieces in wrap_chat_spans(ui, &spans, (self.look.width / scale).floor()) {
                rows += 1;
                self.lines.push_back(Line {
                    pieces,
                    signature: message.signature.clone(),
                    at: message.at,
                    server: message.server,
                });
                // A scrolled view stays on the same text.
                if self.scrolled > 0 && !stacked {
                    self.scrolled += 1;
                    self.unseen = true;
                }
            }
            if self.style.stack {
                self.repeat = Some(Repeat {
                    spans: message.spans,
                    rows,
                    count: repeats,
                    at: message.at,
                });
            }
        }
        while self.lines.len() > self.style.keep.max(1) {
            self.lines.pop_front();
        }
        self.scrolled = self
            .scrolled
            .min(self.lines.len().saturating_sub(self.look.lines_open));
    }

    /// The message as the Chat mod writes it: with the time, and with how often it came. A
    /// repeat takes the rows of the one before it.
    fn styled(&mut self, message: &Message) -> (Vec<FlatSpan>, u32, bool) {
        let note = |text: String| FlatSpan {
            text,
            color: NOTE,
            bold: false,
            marks: 0,
            events: None,
            look: None,
        };
        let mut spans = message.spans.clone();
        mask_nick(&mut spans);
        let mut count = 1;
        let mut stacked = false;
        if self.style.stack
            && let Some(last) = &self.repeat
            && last.spans == message.spans
            && message.at.saturating_duration_since(last.at) < STACK_WITHIN
            && self.lines.back().is_some_and(|line| line.at == last.at)
        {
            count = last.count.saturating_add(1);
            stacked = true;
            let kept = self.lines.len().saturating_sub(last.rows);
            self.lines.truncate(kept);
            spans.push(note(format!(" (x{count})")));
        }
        if self.style.timestamps {
            let now = jiff::Zoned::now().time();
            spans.insert(0, note(format!("[{:02}:{:02}] ", now.hour(), now.minute())));
        }
        (spans, count, stacked)
    }

    /// How far the newest row still has to slide up, with Smooth Chat.
    fn slide(&self, now: Instant) -> f32 {
        let Some(newest) = self.newest.filter(|_| self.style.smooth) else {
            return 0.0;
        };
        let age = now.saturating_duration_since(newest);
        let left = 1.0 - (age.as_secs_f32() / SLIDE.as_secs_f32()).min(1.0);
        left * left * self.look.line_height
    }

    fn fade_alpha(at: Instant, open: bool, now: Instant) -> Option<f32> {
        if open {
            return Some(1.0);
        }
        let age = now.saturating_duration_since(at);
        if age >= CHAT_SHOW {
            return None;
        }
        let t = (CHAT_SHOW - age).as_secs_f32().clamp(0.0, 1.0);
        let alpha = t * t;
        if alpha * 255.0 <= 3.0 {
            None
        } else {
            Some(alpha)
        }
    }

    fn draw_piece(ui: &mut Ui, pen: f32, y: f32, piece: &FlatSpan, alpha: f32) -> f32 {
        let weight = if piece.bold {
            Weight::SemiBold
        } else {
            Weight::Regular
        };
        let color = with_alpha(rgb(piece.color), alpha);
        if !ui.has_mc_font() {
            return crate::v774_server_hud::draw_span(ui, pen, y, piece, weight, color);
        }
        let shadow = piece.shadow(true).map(|dark| with_alpha(dark, alpha));
        crate::v774_server_hud::draw_shaded(ui, (pen, y), piece, weight, (color, shadow))
    }

    /// The "[+2 pending line(s)]" row under the chat, in chat space.
    fn draw_queue(&mut self, ui: &mut Ui, bottom: f32) {
        let count = self.delayed.len();
        if self.queue_label.as_ref().is_none_or(|(n, _)| *n != count) {
            let pattern = self
                .lang
                .get("chat.queue")
                .map_or("[+%s pending line(s)]", String::as_str);
            let text = pattern.replacen("%s", &count.to_string(), 1);
            let span = FlatSpan {
                events: None,
                text,
                color: WHITE,
                bold: false,
                marks: 0,
                look: None,
            };
            self.queue_label = Some((count, span));
        }
        let Some((_, label)) = &self.queue_label else {
            return;
        };
        let alpha = QUEUE_ALPHA * self.look.text_alpha;
        Self::draw_piece(ui, TEXT_ORIGIN, bottom + 1.0, label, alpha);
    }

    /// The chat lies over this line where they meet (`keybinds_more`, oracle run 52189755187).
    fn draw_action_bar(&self, ui: &mut Ui, now: Instant) {
        let (width, height) = ui.size();
        if let Some(bar) = &self.action_bar
            && self.action_bar_shown
            && !self.action_bar_moved
            && let Some(bar_alpha) = bar.alpha(now)
        {
            let total = spans_width(ui, &bar.spans);
            let half = crate::v774_titles::centred(total, 1.0);
            let mut pen = ((width / 2.0).floor() - half).max(0.0);
            let y = height - ACTION_BAR_BOTTOM;
            let backdrop = self.look.backdrop.map(|a| a * bar_alpha);
            crate::v774_titles::text_backdrop(ui, (pen, y), total, 1.0, backdrop);
            let left = ACTION_BAR_SHOW.saturating_sub(now.saturating_duration_since(bar.at));
            let colour = now_playing_color(left.as_secs_f32() * 20.0);
            for piece in &bar.spans {
                pen += if bar.colourful && piece.color == WHITE {
                    let piece = FlatSpan {
                        color: colour,
                        ..piece.clone()
                    };
                    Self::draw_piece(ui, pen, y, &piece, bar_alpha)
                } else {
                    Self::draw_piece(ui, pen, y, piece, bar_alpha)
                };
            }
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, now: Instant, cursor: (f32, f32)) {
        self.wrap(ui, now);
        self.draw_action_bar(ui, now);
        let mut hovered: Option<Arc<SpanEvents>> = None;
        let (width, height) = ui.size();
        let open = self.input.is_some();
        let look = self.look;
        let limit = match (look.visibility, open) {
            (ChatVisibility::Hidden, _) => 0,
            _ if look.scale < MIN_SCALE => 0,
            (_, true) => look.lines_open,
            (_, false) => look.lines_closed,
        };
        // The lines are laid out at full size and then scaled; the cursor goes the other way.
        let scale = look.scale.max(MIN_SCALE);
        let line_cursor = (cursor.0 / scale, cursor.1 / scale);
        // The real client keeps the lines at the same height with the chat open or closed, and
        // rounds it down to a whole chat pixel (real frame at text size 0.75).
        let bottom = ((height - BOTTOM_MARGIN) / scale).floor();
        // Real frames (oracle `chat_default`, `chat_scale`, `chat_size`): the row backgrounds end
        // 12 chat pixels past the chat width, whatever the text size.
        let chat_width = (look.width / scale).floor() + BACKGROUND_EXTRA;
        let skip = if open { self.scrolled } else { 0 };
        let slide = if skip == 0 { self.slide(now) } else { 0.0 };
        // The backgrounds are placed on whole screen pixels before the text is scaled: a scaled soft
        // edge would leave seams between the rows.
        for (row, line) in self.lines.iter().rev().skip(skip).take(limit).enumerate() {
            let Some(fade) = Self::fade_alpha(line.at, open, now) else {
                continue;
            };
            let y = bottom - (row + 1) as f32 * look.line_height + slide;
            let color = rgba(
                0x000000,
                look.background_alpha * self.style.background * fade,
            );
            scaled_rect(ui, scale, (0.0, y, chat_width, look.line_height), color);
            if line.server {
                // Real frames (oracle `chat_fade`): a 2 px bar of 0xd0d0d0 at the left edge, as high as the
                // row, fading with the line.
                let bar = (0.0, y, TAG_BAR_WIDTH, look.line_height);
                scaled_rect(ui, scale, bar, rgba(0xd0d0d0, fade));
            }
        }
        let show_queue = !self.delayed.is_empty() && limit > 0;
        if show_queue {
            let area = (QUEUE_LEFT, bottom, (look.width / scale).floor() + 6.0, LINE);
            scaled_rect(ui, scale, area, rgba(0x000000, look.background_alpha));
        }
        if open && limit > 0 && self.lines.len() > limit {
            let (total, shown) = (self.lines.len(), limit);
            let (height, lift) = scrollbar(total, shown, self.scrolled, look.line_height as usize);
            let x = (look.width / scale).ceil() + SCROLLBAR_LEFT;
            let y = bottom - lift - height;
            let colour = if self.unseen { 0xcc3333 } else { 0x3333aa };
            scaled_rect(
                ui,
                scale,
                (x, y, 1.0, height),
                rgba(colour, SCROLLBAR_ALPHA),
            );
            let right = (x + 1.0, y, 1.0, height);
            scaled_rect(ui, scale, right, rgba(0xcccccc, SCROLLBAR_ALPHA));
        }
        let first_vertex = ui.vertex_count();
        // Real frames (oracle `1.21.11-shots-fonts`, `chat_more`): a tall picture of a font lies over the
        // line above it and under the line below, so the texts are drawn from the top row down.
        let rows = self.lines.iter().rev().skip(skip).take(limit).enumerate();
        for (row, line) in rows.rev() {
            let Some(fade) = Self::fade_alpha(line.at, open, now) else {
                continue;
            };
            let y = bottom - (row + 1) as f32 * look.line_height + slide;
            let alpha = fade * look.text_alpha;
            // Real frames (oracle `chat_default`, `chat_look`): the glyphs sit 1 GUI pixel below the row
            // top at 9 px rows and 3 at 13 px rows, which is `5/9 * row height - 4` rounded down.
            let y = y + (look.line_height * 5.0 / 9.0 - 4.0).floor();
            let row_top = bottom - (row + 1) as f32 * look.line_height;
            let on_row =
                open && line_cursor.1 >= row_top && line_cursor.1 < row_top + look.line_height;
            let mut pen = TEXT_ORIGIN;
            for piece in &line.pieces {
                let start = pen;
                pen += Self::draw_piece(ui, pen, y, piece, alpha);
                if on_row && hovered.is_none() && line_cursor.0 >= start && line_cursor.0 < pen {
                    hovered.clone_from(&piece.events);
                }
            }
        }
        self.queue_rect = None;
        if show_queue {
            self.draw_queue(ui, bottom);
            if open {
                self.queue_rect = Some(
                    [QUEUE_LEFT, bottom, chat_width - 2.0 * QUEUE_LEFT, LINE].map(|v| v * scale),
                );
            }
        }
        if scale != 1.0 {
            // Glyph edges that fall on a pixel centre round down on screen, as in the real client.
            let centre = 1.0 / 64.0 / ui.scale() / (1.0 - scale);
            ui.scale_since(first_vertex, (-centre, centre), (scale, scale));
        }
        self.hover = hovered;
        let Some(input) = &mut self.input else {
            return;
        };
        input.read_command(&self.commands, &self.lang);
        let strip_top = height - INPUT_STRIP_HEIGHT;
        let strip = [2.0, strip_top, width - 4.0, 12.0];
        ui.rect(
            strip[0],
            strip[1],
            strip[2],
            strip[3],
            rgba(0x000000, 0.5),
            0.0,
        );
        self.input_rect = Some(strip);
        ui.typing_at(2.0, strip_top, width - 4.0, 12.0);
        let place = LinePlace {
            x: INPUT_LEFT,
            y: strip_top + 2.0,
            room: width - INPUT_LEFT - INPUT_RIGHT,
            gap: 0.0,
            caret: LINE + 1.0,
            offers_x: INPUT_LEFT,
            usage_x: INPUT_LEFT,
            offers: OffersPlace::Above(height - LIST_BOTTOM),
            offers_alpha: LIST_ALPHA,
        };
        input.draw_line(ui, &place, true);
        let moved = std::mem::replace(&mut self.cursor, cursor) != cursor;
        self.list_rect = input.draw_offers(ui, &place, cursor, moved);
        self.draw_overlays(ui, cursor);
    }

    /// The item under the mouse in the chat: the caller draws its tooltip, which needs the
    /// registries and the item list.
    pub fn hovered_item(&self) -> Option<Arc<SpanEvents>> {
        self.hover.clone().filter(|events| {
            events
                .hover
                .as_ref()
                .is_some_and(|hover| hover.item.is_some())
        })
    }

    fn draw_overlays(&mut self, ui: &mut Ui, cursor: (f32, f32)) {
        let (width, _) = ui.size();
        if let Some(events) = self.hover.clone()
            && let Some(hover) = &events.hover
            && hover.item.is_none()
        {
            let max = (width / 2.0).max(HOVER_MIN_WIDTH);
            let stale = !matches!(
                &self.hover_layout,
                Some(layout) if Arc::ptr_eq(&layout.events, &events) && layout.width == max
            );
            if stale {
                let lines = hover
                    .lines
                    .iter()
                    .flat_map(|line| wrap_spans(ui, line, max))
                    .collect();
                self.hover_layout = Some(HoverLayout {
                    events: events.clone(),
                    width: max,
                    lines,
                });
            }
            if let Some(layout) = &self.hover_layout {
                draw_tooltip(ui, &layout.lines, cursor);
            }
        }
    }
}

/// A span in `color` without its marks, with its shadow. Returns how wide it is.
pub(crate) fn shadowed_span(ui: &mut Ui, x: f32, y: f32, span: &FlatSpan, color: u32) -> f32 {
    ui.in_font(span.font(), |ui| {
        if span.look.as_ref().is_some_and(|look| look.shadow.is_some()) {
            if let Some(shadow) = span.shadow(true) {
                let (x, y) = (x + 1.0, y + 1.0);
                ui.text(x, y, &span.text, TEXT_SIZE, Weight::Regular, shadow);
            }
            ui.text(x, y, &span.text, TEXT_SIZE, Weight::Regular, rgb(color));
        } else {
            crate::v774_options::shadowed(ui, x, y, &span.text, color);
        }
        ui.text_width(&span.text, TEXT_SIZE, Weight::Regular)
    })
}

/// Text with the game font's drop shadow (a quarter of the colour, one pixel down and right).
pub(crate) fn shadowed_text(ui: &mut Ui, x: f32, y: f32, text: &str, color: u32) {
    if ui.has_mc_font() {
        let shadow = (color & 0xfcfcfc) >> 2;
        ui.text(
            x + 1.0,
            y + 1.0,
            text,
            TEXT_SIZE,
            Weight::Regular,
            rgb(shadow),
        );
    }
    ui.text(x, y, text, TEXT_SIZE, Weight::Regular, rgb(color));
}

fn contains(rect: [f32; 4], point: (f32, f32)) -> bool {
    point.0 >= rect[0]
        && point.0 < rect[0] + rect[2]
        && point.1 >= rect[1]
        && point.1 < rect[1] + rect[3]
}

/// The tooltip box and its text, the same for every tooltip of the game: lines 10 apart with
/// 2 more under the first, at the cursor plus (12, -12), on a box 4 wider than the text on
/// every side (measured on the real client's item, offer, tab and map tooltips, runs
/// 50515828661, 50489123115 and 50498370824).
pub fn draw_tooltip(ui: &mut Ui, lines: &[Vec<FlatSpan>], cursor: (f32, f32)) {
    draw_tooltip_around(ui, lines, cursor, (0.0, 0.0));
}

/// [`draw_tooltip`] with room for a drawing of size `part` under the first line
/// (a bundle's contents). Returns where the drawing's top left corner goes.
pub fn draw_tooltip_around(
    ui: &mut Ui,
    lines: &[Vec<FlatSpan>],
    cursor: (f32, f32),
    part: (f32, f32),
) -> (f32, f32) {
    if lines.is_empty() {
        return (0.0, 0.0);
    }
    let widest = lines
        .iter()
        .map(|line| spans_width(ui, line))
        .fold(part.0, f32::max);
    let (x, y, w, h) = tooltip_rect(widest, lines.len(), part.1, cursor, ui.size());
    let y = scrolled_top(ui, lines, y, h);
    draw_tooltip_box(ui, x, y, w, h);
    for (row, line) in lines.iter().enumerate() {
        let mut pen = x + TOOLTIP_PAD;
        let below = if row > 0 {
            TOOLTIP_TITLE_GAP + part.1
        } else {
            0.0
        };
        let line_y = y + TOOLTIP_PAD + row as f32 * TOOLTIP_PITCH + below;
        for piece in line {
            pen += ChatOverlay::draw_piece(ui, pen, line_y, piece, 1.0);
        }
    }
    (
        x + TOOLTIP_PAD + ((widest - part.0) / 2.0).floor(),
        y + TOOLTIP_PAD + TOOLTIP_PITCH + TOOLTIP_TITLE_GAP,
    )
}

/// Where the box goes: left of the cursor when the text would leave the screen on the right,
/// but not left of 4, and its text no lower than 3 above the bottom edge, even if the top then
/// leaves the screen (short, tall and over-wide tooltips of run 51054841142).
fn tooltip_rect(
    text_width: f32,
    lines: usize,
    part_height: f32,
    cursor: (f32, f32),
    screen: (f32, f32),
) -> (f32, f32, f32, f32) {
    // One line takes its glyph height alone; more take the pitch each, the gap included.
    let text_height = if lines == 1 && part_height == 0.0 {
        TOOLTIP_PITCH - TOOLTIP_TITLE_GAP
    } else {
        lines as f32 * TOOLTIP_PITCH + part_height
    };
    // The real client's mouse position is a whole GUI pixel.
    let cursor = (cursor.0.floor(), cursor.1.floor());
    let mut x = cursor.0 + 12.0;
    if x + text_width > screen.0 {
        x = (x - 24.0 - text_width).max(4.0);
    }
    let y = (cursor.1 - 12.0).min(screen.1 - text_height - 3.0);
    (
        x - TOOLTIP_PAD,
        y - TOOLTIP_PAD,
        text_width + 2.0 * TOOLTIP_PAD,
        text_height + 2.0 * TOOLTIP_PAD,
    )
}

/// The dark box with its corner pixels cut away and, one pixel inside it, the purple outline
/// fading from 80,0,255 to 40,0,127 (31 % opaque).
fn draw_tooltip_box(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
    if crate::v774_frames::tooltip(ui, (x, y, w, h)) {
        return;
    }
    let back = rgba(0x100010, 0.94);
    ui.rect(x + 1.0, y, w - 2.0, 1.0, back, 0.0);
    ui.rect(x, y + 1.0, w, h - 2.0, back, 0.0);
    ui.rect(x + 1.0, y + h - 1.0, w - 2.0, 1.0, back, 0.0);
    let (from, to) = (rgba(0x5000ff, 0.31), rgba(0x28007f, 0.31));
    ui.rect(x + 1.0, y + 1.0, w - 2.0, 1.0, from, 0.0);
    ui.rect(x + 1.0, y + h - 2.0, w - 2.0, 1.0, to, 0.0);
    ui.gradient_rect((x + 1.0, y + 2.0, 1.0, h - 4.0), (from, to), 0.0);
    ui.gradient_rect((x + w - 2.0, y + 2.0, 1.0, h - 4.0), (from, to), 0.0);
}

fn with_alpha(color: Color, alpha: f32) -> Color {
    [color[0], color[1], color[2], color[3] * alpha]
}

fn weight_of(bold: bool) -> Weight {
    if bold {
        Weight::SemiBold
    } else {
        Weight::Regular
    }
}

pub fn spans_width(ui: &mut Ui, spans: &[FlatSpan]) -> f32 {
    spans
        .iter()
        .map(|piece| {
            ui.in_font(piece.font(), |ui| {
                ui.text_width(&piece.text, TEXT_SIZE, weight_of(piece.bold))
            })
        })
        .sum()
}

fn char_width(ui: &mut Ui, c: char, span: &FlatSpan) -> f32 {
    ui.in_font(span.font(), |ui| {
        ui.text_width(c.encode_utf8(&mut [0; 4]), TEXT_SIZE, weight_of(span.bold))
    })
}

fn push_wrapped(piece: &mut String, span: &FlatSpan, lines: &mut [Vec<FlatSpan>]) {
    if piece.is_empty() {
        return;
    }
    if let Some(last) = lines.last_mut() {
        push_piece(piece, &style_of_span(span), last);
    }
    piece.clear();
}

/// Splits `spans` at newlines and wraps them at word boundaries.
pub fn wrap_spans(ui: &mut Ui, spans: &[FlatSpan], wrap_width: f32) -> Vec<Vec<FlatSpan>> {
    wrap_spans_with(ui, spans, wrap_width, false)
}

/// Like `wrap_spans` with the chat's quirk: a line that breaks at a space gives the space to the
/// start of the next line (real 1.21.11 chat frames, oracle `chat_default`).
pub fn wrap_chat_spans(ui: &mut Ui, spans: &[FlatSpan], wrap_width: f32) -> Vec<Vec<FlatSpan>> {
    wrap_spans_with(ui, spans, wrap_width, true)
}

fn wrap_spans_with(
    ui: &mut Ui,
    spans: &[FlatSpan],
    wrap_width: f32,
    keep_space: bool,
) -> Vec<Vec<FlatSpan>> {
    let mut lines: Vec<Vec<FlatSpan>> = vec![Vec::new()];
    let mut width = 0.0f32;
    let mut at_line_start = true;
    for span in spans {
        let mut piece = String::new();
        let mut word = String::new();
        let mut word_width = 0.0f32;
        let flush_word = |word: &mut String,
                          word_width: &mut f32,
                          piece: &mut String,
                          width: &mut f32,
                          at_line_start: &mut bool,
                          lines: &mut Vec<Vec<FlatSpan>>| {
            if word.is_empty() {
                return;
            }
            if *width + *word_width > wrap_width && !*at_line_start {
                if keep_space {
                    if piece.ends_with(' ') {
                        piece.pop();
                    } else if let Some(last) = lines.last_mut().and_then(|line| line.last_mut())
                        && last.text.ends_with(' ')
                    {
                        last.text.pop();
                    }
                }
                push_wrapped(piece, span, lines);
                lines.push(Vec::new());
                *width = 0.0;
                *at_line_start = true;
                if keep_space {
                    // The indent does not count against the chat width (real frame `chat_size`).
                    piece.push(' ');
                    *at_line_start = false;
                }
            }
            piece.push_str(word);
            *width += *word_width;
            *at_line_start = false;
            word.clear();
            *word_width = 0.0;
        };
        for c in span.text.chars() {
            if c == '\n' {
                flush_word(
                    &mut word,
                    &mut word_width,
                    &mut piece,
                    &mut width,
                    &mut at_line_start,
                    &mut lines,
                );
                push_wrapped(&mut piece, span, &mut lines);
                lines.push(Vec::new());
                width = 0.0;
                at_line_start = true;
                continue;
            }
            let advance = char_width(ui, c, span);
            if c == ' ' {
                flush_word(
                    &mut word,
                    &mut word_width,
                    &mut piece,
                    &mut width,
                    &mut at_line_start,
                    &mut lines,
                );
                if !at_line_start {
                    piece.push(' ');
                    width += advance;
                }
                continue;
            }
            word.push(c);
            word_width += advance;
            if word_width > wrap_width {
                for wc in word.drain(..) {
                    let advance = char_width(ui, wc, span);
                    if width + advance > wrap_width && !at_line_start {
                        push_wrapped(&mut piece, span, &mut lines);
                        lines.push(Vec::new());
                        width = 0.0;
                    }
                    piece.push(wc);
                    width += advance;
                    at_line_start = false;
                }
                word_width = 0.0;
            }
        }
        flush_word(
            &mut word,
            &mut word_width,
            &mut piece,
            &mut width,
            &mut at_line_start,
            &mut lines,
        );
        push_wrapped(&mut piece, span, &mut lines);
    }
    lines
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::hud::clientbound::CompletionMatch;

    use super::*;

    fn spans_plain(spans: &[FlatSpan]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    fn lang() -> HashMap<String, String> {
        [
            ("chat.type.text".to_string(), "<%s> %s".to_string()),
            ("chat.type.emote".to_string(), "* %s %s".to_string()),
            (
                "multiplayer.player.joined".to_string(),
                "%s joined the game".to_string(),
            ),
            ("swap".to_string(), "%2$s then %1$s".to_string()),
        ]
        .into_iter()
        .collect()
    }

    fn compound(entries: Vec<(&str, Nbt)>) -> Nbt {
        Nbt::Compound(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        )
    }

    fn text(s: &str) -> Nbt {
        Nbt::String(s.into())
    }

    #[test]
    fn a_saved_screenshot_is_an_underlined_link_to_the_file() {
        let mut overlay = ChatOverlay::new(lang());
        let path = Path::new("/tmp/shots/2026-01-01_10.00.00.png");
        overlay.screenshot_saved(path, false, Instant::now());
        let spans = &overlay.messages.back().unwrap().spans;
        assert_eq!(spans[0].text, "Saved screenshot as ");
        assert_eq!(spans[1].text, "2026-01-01_10.00.00.png");
        assert_eq!(spans[1].marks, MARK_UNDERLINE);
        let click = spans[1].events.as_ref().unwrap().click.clone();
        assert_eq!(click, Some(ClickEvent::OpenFile(path.to_path_buf())));
    }

    #[test]
    fn a_saved_screenshot_can_be_copied_with_a_click() {
        let mut overlay = ChatOverlay::new(lang());
        let path = Path::new("/tmp/shots/2026-01-01_10.00.00.png");
        overlay.screenshot_saved(path, true, Instant::now());
        let spans = overlay.messages.back().unwrap().spans.clone();
        let line: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(line, "Saved screenshot as 2026-01-01_10.00.00.png [Copy]");
        let button = spans.iter().find(|span| span.text == "Copy").unwrap();
        overlay.open("", Instant::now());
        overlay.hover = button.events.clone();
        let outcome = overlay.press((0.0, 0.0), false);
        assert_eq!(outcome.copy_file.as_deref(), Some(path));
        assert_eq!(outcome.open_file, None);
    }

    #[test]
    fn a_screenshot_notice_takes_its_colour_from_the_code() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.screenshot_notice("\u{a7}aCopied to the clipboard", Instant::now());
        let span = &overlay.messages.back().unwrap().spans[0];
        assert_eq!(span.text, "Copied to the clipboard");
        assert_eq!(span.color, 0x55ff55);
    }

    #[test]
    fn a_translation_short_of_arguments_shows_its_pattern() {
        assert_eq!(arguments_needed("%s: %s"), 2);
        assert_eq!(arguments_needed("%2$s and %1$s, 100%%"), 2);
        assert_eq!(arguments_needed("100%% sure"), 0);
    }

    /// `1.21.11-shots-fonts`, frames `chat_styles` and `chat_more`: children keep the font and the
    /// shadow of their parent, and colour codes change neither.
    #[test]
    fn fonts_and_shadow_colours_are_passed_on() {
        let half_green = Nbt::List([0.0, 1.0, 0.0, 0.5].map(Nbt::Float).into());
        let component = compound(vec![
            ("text", text("A\u{a7}cB\u{a7}rC")),
            ("font", text("hud")),
            ("shadow_color", Nbt::Int(-65536)),
            (
                "extra",
                Nbt::List(vec![
                    compound(vec![("text", text("d")), ("shadow_color", Nbt::Int(0))]),
                    compound(vec![("text", text("e")), ("font", text("a:b/c"))]),
                    compound(vec![
                        ("text", text("f")),
                        ("font", text("minecraft:default")),
                        ("shadow_color", half_green),
                    ]),
                ]),
            ),
        ]);
        let spans = flatten(&component, &lang());
        let looks: Vec<_> = spans
            .iter()
            .map(|span| (span.text.as_str(), span.font(), span.shadow(true)))
            .collect();
        let (hud, red) = (Some("minecraft:hud"), Some([1.0, 0.0, 0.0, 1.0]));
        let green = Some([0.0, 1.0, 0.0, 127.0 / 255.0]);
        assert_eq!(
            looks,
            [
                ("A", hud, red),
                ("B", hud, red),
                ("C", hud, red),
                ("d", hud, None),
                ("e", Some("a:b/c"), red),
                ("f", None, green),
            ]
        );
        assert_eq!(spans[0].shadow(false), red, "also where none is usual");
        let usual = flatten(&compound(vec![("text", text("a"))]), &lang());
        assert_eq!(usual[0].look, None);
        assert_eq!(usual[0].shadow(false), None);
        assert_eq!(usual[0].shadow(true), Some([0.25, 0.25, 0.25, 1.0]));
    }

    /// `1.21.11-shots-fonts`, frames `chat_objects` and `window_shadow`.
    #[test]
    fn sprites_and_heads_are_letters_of_their_own() {
        let component = compound(vec![
            ("sprite", text("block/stone")),
            ("bold", Nbt::Byte(1)),
            ("shadow_color", Nbt::Int(-65536)),
            (
                "extra",
                Nbt::List(vec![
                    text("a"),
                    compound(vec![("player", text("Steve")), ("color", text("red"))]),
                ]),
            ),
        ]);
        let spans = flatten(&component, &lang());
        let texts: Vec<_> = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, ["\u{fffc}", "a", "\u{fffc}"]);
        let objects: Vec<_> = spans.iter().map(FlatSpan::is_object).collect();
        assert_eq!(objects, [true, false, true]);
        let plain = crate::v774_containers::flat_text(&component, &lang());
        assert_eq!(plain, "a", "a text of one colour leaves them out");
        assert!(spans.iter().all(|span| span.bold));
        let red = Some([1.0, 0.0, 0.0, 1.0]);
        assert!(spans.iter().all(|span| span.shadow(true) == red));
        assert_eq!(spans[1].font(), None);
        assert_ne!(spans[0].font(), spans[2].font());
        assert_eq!(spans[2].color, 0xff5555);
        let written = compound(vec![("text", text("b")), ("sprite", text("block/stone"))]);
        assert_eq!(flatten(&written, &lang())[0].text, "b");
    }

    #[test]
    fn the_first_text_of_a_list_is_the_parent_of_the_others() {
        let red = compound(vec![("text", text("a")), ("color", text("red"))]);
        let list = Nbt::List(vec![red, text("b")]);
        let colors = |tag: &Nbt| {
            let spans = flatten(tag, &lang());
            let colors = spans.iter().map(|span| (span.text.clone(), span.color));
            colors.collect::<Vec<_>>()
        };
        assert_eq!(colors(&list), [("ab".to_string(), 0xff5555)]);
        let extra = compound(vec![("text", text("")), ("extra", list)]);
        let apart = [("a".to_string(), 0xff5555), ("b".to_string(), 0xffffff)];
        assert_eq!(colors(&extra), apart);
    }

    #[test]
    fn a_list_of_mixed_numbers_is_a_shadow_colour_too() {
        let wrapped = |number| compound(vec![("", number)]);
        let numbers = [Nbt::Int(1), Nbt::Double(0.0), Nbt::Int(0), Nbt::Int(1)];
        let list = Nbt::List(numbers.map(wrapped).into());
        assert_eq!(shadow_color(&list), Some(0xffff_0000));
        assert_eq!(shadow_color(&Nbt::List(vec![Nbt::Int(1)])), None);
        assert_eq!(shadow_color(&text("red")), None);
        assert_eq!(shadow_color(&Nbt::Long(0xff00_ff00)), Some(0xff00_ff00));
    }

    #[test]
    fn italic_underline_and_strikethrough_come_from_json_and_legacy_codes() {
        let component = compound(vec![
            ("text", text("a ")),
            ("italic", Nbt::Byte(1)),
            (
                "extra",
                Nbt::List(vec![
                    compound(vec![("text", text("b")), ("underlined", Nbt::Byte(1))]),
                    compound(vec![("text", text("c")), ("italic", Nbt::Byte(0))]),
                ]),
            ),
        ]);
        let marks: Vec<u8> = flatten(&component, &lang())
            .iter()
            .map(|s| s.marks)
            .collect();
        assert_eq!(marks, [MARK_ITALIC, MARK_ITALIC | MARK_UNDERLINE, 0]);
        let obf = flatten(&text("\u{a7}kx\u{a7}cy"), &lang());
        assert_eq!(obf[0].marks, MARK_OBFUSCATED);
        assert_eq!(obf[1].marks, 0);
        let legacy = flatten(&text("\u{a7}ox\u{a7}my\u{a7}cz"), &lang());
        let marks: Vec<u8> = legacy.iter().map(|s| s.marks).collect();
        // A colour code clears every format, as in vanilla.
        assert_eq!(marks, [MARK_ITALIC, MARK_ITALIC | MARK_STRIKE, 0]);
    }

    /// `keybinds` and `keybinds_more`, oracle run 52189755187.
    #[test]
    fn a_text_names_the_players_own_key() {
        let mut options = GameOptions::default();
        let chat = ChatOverlay::new(lang());
        let named = |chat: &ChatOverlay, key: &str| {
            let line = compound(vec![
                ("text", text("Press ")),
                (
                    "extra",
                    Nbt::List(vec![compound(vec![("keybind", text(key))])]),
                ),
            ]);
            spans_plain(&flatten(&line, chat.lang()))
        };
        assert_eq!(named(&chat, "key.jump"), "Press key.jump", "not told yet");
        name_keys(&options, chat.lang());
        for (key, name) in [
            ("key.jump", "Space"),
            ("key.sneak", "Left Shift"),
            ("key.attack", "Left Button"),
            ("key.use", "Right Button"),
            ("key.hotbar.1", "1"),
            ("key.inventory", "E"),
            ("key.swapOffhand", "F"),
            ("key.saveToolbarActivator", "C"),
            ("key.spectatorOutlines", "Not Bound"),
            ("key.quickActions", "G"),
            ("key.playerlist", "Tab"),
            ("key.chat", "T"),
            ("key.none.such", "key.none.such"),
            ("key.streamStartStop", "key.streamStartStop"),
        ] {
            assert_eq!(named(&chat, key), format!("Press {name}"));
        }
        options
            .keys
            .set(Action::Jump, crate::keybinds::Bind::Mouse(1))
            .unwrap();
        name_keys(&options, chat.lang());
        assert_eq!(named(&chat, "key.jump"), "Press Right Button");
    }

    #[test]
    fn flatten_reads_text_extra_colors_and_bold() {
        let component = compound(vec![
            ("text", text("Hello ")),
            (
                "extra",
                Nbt::List(vec![
                    compound(vec![("text", text("world")), ("color", text("red"))]),
                    compound(vec![
                        ("text", text("!")),
                        ("color", text("#12ab34")),
                        ("bold", Nbt::Byte(1)),
                    ]),
                ]),
            ),
        ]);
        let spans = flatten(&component, &lang());
        assert_eq!(
            spans,
            vec![
                FlatSpan {
                    events: None,
                    text: "Hello ".into(),
                    color: WHITE,
                    bold: false,
                    marks: 0,
                    look: None,
                },
                FlatSpan {
                    events: None,
                    text: "world".into(),
                    color: 0xff5555,
                    bold: false,
                    marks: 0,
                    look: None,
                },
                FlatSpan {
                    events: None,
                    text: "!".into(),
                    color: 0x12ab34,
                    bold: true,
                    marks: 0,
                    look: None,
                },
            ]
        );
    }

    #[test]
    fn flatten_keeps_wrapped_strings_and_numbers() {
        let wrapped = |value: Nbt| compound(vec![("", value)]);
        let component = compound(vec![
            ("translate", text("swap")),
            (
                "with",
                Nbt::List(vec![wrapped(text("a")), wrapped(Nbt::Int(6000))]),
            ),
            (
                "extra",
                Nbt::List(vec![
                    wrapped(text("!")),
                    compound(vec![("text", text("?"))]),
                    wrapped(Nbt::Double(1.0)),
                ]),
            ),
        ]);
        let plain: String = flatten(&component, &lang())
            .iter()
            .map(|span| span.text.as_str())
            .collect();
        assert_eq!(plain, "6000 then a!?1.0");
    }

    #[test]
    fn flatten_resolves_translations_with_positional_arguments() {
        let component = compound(vec![
            ("translate", text("multiplayer.player.joined")),
            ("color", text("yellow")),
            (
                "with",
                Nbt::List(vec![compound(vec![
                    ("text", text("Steve")),
                    ("color", text("green")),
                ])]),
            ),
        ]);
        let spans = flatten(&component, &lang());
        assert_eq!(
            spans,
            vec![
                FlatSpan {
                    events: None,
                    text: "Steve".into(),
                    color: 0x55ff55,
                    bold: false,
                    marks: 0,
                    look: None,
                },
                FlatSpan {
                    events: None,
                    text: " joined the game".into(),
                    color: 0xffff55,
                    bold: false,
                    marks: 0,
                    look: None,
                },
            ]
        );
        let swap = compound(vec![
            ("translate", text("swap")),
            ("with", Nbt::List(vec![text("a"), text("b")])),
        ]);
        assert_eq!(spans_plain(&flatten(&swap, &lang())), "b then a");
    }

    #[test]
    fn flatten_splits_legacy_section_sign_codes() {
        let spans = flatten(&text("\u{a7}cWarn\u{a7}l!\u{a7}r ok"), &lang());
        assert_eq!(
            spans,
            vec![
                FlatSpan {
                    events: None,
                    text: "Warn".into(),
                    color: 0xff5555,
                    bold: false,
                    marks: 0,
                    look: None,
                },
                FlatSpan {
                    events: None,
                    text: "!".into(),
                    color: 0xff5555,
                    bold: true,
                    marks: 0,
                    look: None,
                },
                FlatSpan {
                    events: None,
                    text: " ok".into(),
                    color: WHITE,
                    bold: false,
                    marks: 0,
                    look: None,
                },
            ]
        );
    }

    #[test]
    fn flatten_caps_hostile_depth_and_span_count() {
        let mut deep = text("leaf");
        for _ in 0..MAX_DEPTH + 4 {
            deep = compound(vec![("extra", Nbt::List(vec![deep]))]);
        }
        assert!(flatten(&deep, &lang()).is_empty());
        let wide = compound(vec![(
            "extra",
            Nbt::List((0..600).map(|_| text("x")).collect()),
        )]);
        assert!(flatten(&wide, &lang()).len() <= MAX_SPANS);
    }

    /// A resource pack's `"%1$s%1$s"`, nested in itself: 2^32 letters without a limit.
    #[test]
    fn a_translation_that_doubles_its_argument_stays_small() {
        let mut lang = lang();
        lang.insert("twice".into(), "%1$s%1$s".into());
        let mut nested = text("letters");
        for _ in 0..MAX_DEPTH {
            nested = compound(vec![
                ("translate", text("twice")),
                ("with", Nbt::List(vec![nested])),
            ]);
        }
        let shown: usize = flatten(&nested, &lang).iter().map(|s| s.text.len()).sum();
        assert!(shown <= MAX_COMPONENT_BYTES, "{shown} bytes");
        assert_eq!(spans_plain(&flatten(&text("after"), &lang)), "after");
    }

    /// Counted in steps, so a slow computer does not matter.
    #[test]
    fn huge_components_give_a_short_bare_text_in_few_steps() {
        let huge = "x".repeat(65_535);
        let mut nested = compound(vec![("text", text(&huge))]);
        for _ in 0..40 {
            nested = compound(vec![
                ("translate", text("no.such.key")),
                ("fallback", text(&format!("%s{}", &huge[..65_000]))),
                ("with", Nbt::List(vec![nested])),
            ]);
        }
        let many = Nbt::List(vec![compound(vec![("text", text(""))]); 300_000]);
        let places = compound(vec![
            ("translate", text("no.such.key")),
            ("fallback", text(&"%1$s".repeat(16_000))),
            ("with", Nbt::List(vec![text(&huge)])),
        ]);
        let words = lang();
        for tag in [
            text(&huge),
            nested,
            many,
            places,
            text(&"\u{1f600}".repeat(16_000)),
        ] {
            let mut steps = MAX_BARE_STEPS;
            let mut out = String::new();
            let mut bare = BareText {
                lang: &words,
                steps: &mut steps,
            };
            bare.write(&tag, 0, &mut out);
            assert!(out.len() <= MAX_BARE_TEXT, "{}", out.len());
        }
        assert_eq!(bare_text(&text(&huge), &words).len(), huge.len());
        let twice = Nbt::List(vec![text(&huge), text(&huge)]);
        assert_eq!(bare_text(&twice, &words).len(), MAX_BARE_TEXT);
    }

    #[test]
    fn unknown_translation_keys_print_the_fallback_or_the_key() {
        let shown = |fallback: Option<&str>| {
            let mut entries = vec![
                ("translate", text("some.missing.key")),
                ("with", Nbt::List(vec![text("one"), text("two")])),
            ];
            entries.extend(fallback.map(|fallback| ("fallback", text(fallback))));
            spans_plain(&flatten(&compound(entries), &lang()))
        };
        // Runs 52197944324 and 52199719732 (`1.21.11-network/signs`, `signs_more`).
        assert_eq!(shown(None), "some.missing.key");
        assert_eq!(shown(Some("%2$s, %s")), "two, one");
        assert_eq!(shown(Some("%s %s %s")), "%s %s %s");
    }

    fn open_overlay() -> ChatOverlay {
        let mut overlay = ChatOverlay::new(lang());
        overlay.open("", Instant::now());
        overlay
    }

    fn type_text(overlay: &mut ChatOverlay, text: &str) {
        overlay.key(KeyCode::KeyA, Some(text), false, false, false);
    }

    fn press(overlay: &mut ChatOverlay, code: KeyCode) -> KeyOutcome {
        overlay.key(code, None, false, false, false)
    }

    #[test]
    fn enter_sends_a_message_and_closes() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "hello there");
        let outcome = press(&mut overlay, KeyCode::Enter);
        assert!(outcome.closed);
        assert!(!overlay.is_open());
        assert_eq!(outcome.send, Some(Send::Message("hello there".into())));
    }

    #[test]
    fn a_slash_line_sends_a_command_without_the_slash() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "/kill all");
        let outcome = press(&mut overlay, KeyCode::Enter);
        assert_eq!(outcome.send, Some(Send::Command("kill all".into())));
    }

    /// The lines of `typed_spaces` and what the real client sent for them (run 52336978176).
    #[test]
    fn spaces_of_a_typed_line_go_out_like_the_real_clients() {
        let command = |text: &str| Some(Send::Command(text.into()));
        let message = |text: &str| Some(Send::Message(text.into()));
        for (typed, sent) in [
            ("  before and after  ", message("before and after")),
            ("one two  three   four", message("one two three four")),
            ("/say2 a  b   c", command("say2 a b c")),
            ("/tell2 somebody   a  b", command("tell2 somebody a b")),
            (" /say2 a space first", command("say2 a space first")),
            ("/ say2 a space after", command(" say2 a space after")),
            ("/", command("")),
            (
                "/say2  two spaces after the name",
                command("say2 two spaces after the name"),
            ),
            ("//say2 twice", command("/say2 twice")),
            ("   ", None),
        ] {
            let mut overlay = open_overlay();
            type_text(&mut overlay, typed);
            assert_eq!(press(&mut overlay, KeyCode::Enter).send, sent, "{typed:?}");
        }
    }

    #[test]
    fn only_an_empty_box_closes_when_the_sleeper_gets_up() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "two");
        overlay.close_empty();
        assert!(overlay.is_open());
        press(&mut overlay, KeyCode::Enter);
        overlay.open("", Instant::now());
        overlay.close_empty();
        assert!(!overlay.is_open());
    }

    #[test]
    fn escape_cancels_without_sending() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "draft");
        let outcome = press(&mut overlay, KeyCode::Escape);
        assert!(outcome.closed);
        assert_eq!(outcome.send, None);
        assert!(!overlay.is_open());
    }

    #[test]
    fn empty_and_blank_input_send_nothing() {
        let mut overlay = open_overlay();
        assert_eq!(press(&mut overlay, KeyCode::Enter).send, None);
        let mut blank = open_overlay();
        type_text(&mut blank, "   ");
        assert_eq!(press(&mut blank, KeyCode::Enter).send, None);
    }

    #[test]
    fn typing_is_capped_at_the_vanilla_length_limit() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, &"a".repeat(300));
        let outcome = press(&mut overlay, KeyCode::Enter);
        match outcome.send {
            Some(Send::Message(text)) => assert_eq!(text.encode_utf16().count(), 256),
            other => panic!("expected a capped message, got {other:?}"),
        }
    }

    #[test]
    fn arrows_walk_the_history_and_restore_the_draft() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "first");
        press(&mut overlay, KeyCode::Enter);
        overlay.open("", Instant::now());
        type_text(&mut overlay, "second");
        press(&mut overlay, KeyCode::Enter);
        overlay.open("", Instant::now());
        type_text(&mut overlay, "draft");
        press(&mut overlay, KeyCode::ArrowUp);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "second");
        press(&mut overlay, KeyCode::ArrowUp);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "first");
        press(&mut overlay, KeyCode::ArrowDown);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "second");
        press(&mut overlay, KeyCode::ArrowDown);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "draft");
    }

    /// As in oracle run 51062826608, frames `history`, `history_partial` and
    /// `history_partial_tab`.
    #[test]
    fn a_recalled_command_shows_its_first_suggestion_without_a_list() {
        let mut overlay = open_overlay();
        let nodes = crate::v774_command_line::nodes_from_json(&serde_json::json!([
            {"name": "", "children": [1]},
            {"name": "gamemode", "children": [2]},
            {"name": "gamemode", "parser": 42, "run": true}
        ]));
        overlay.set_commands(nodes, 0, &RegistryLookups::empty(), &BlockRegistry::empty());
        for line in ["/gamemode c", "/gamemode creative"] {
            type_text(&mut overlay, line);
            press(&mut overlay, KeyCode::Enter);
            overlay.open("", Instant::now());
        }
        let mut ui = Ui::new();
        press(&mut overlay, KeyCode::ArrowUp);
        assert!(overlay.input.as_ref().unwrap().recalled.is_none());
        press(&mut overlay, KeyCode::ArrowUp);
        draw(&mut overlay, &mut ui, Instant::now());
        let input = overlay.input.as_ref().unwrap();
        assert_eq!(input.edit.text(), "/gamemode c");
        assert!(input.list.is_none());
        let first = input.recalled.as_ref().unwrap();
        assert_eq!(first.items[first.selected], "creative");
        let (_, _, _, command) = input.command.as_ref().unwrap();
        assert!(matches!(command.hint, Some(Hint::Usage { at: 10, .. })));
        press(&mut overlay, KeyCode::Tab);
        let input = overlay.input.as_ref().unwrap();
        assert!(input.recalled.is_none() && input.list.is_some());
        press(&mut overlay, KeyCode::Escape);
        assert!(overlay.input.as_ref().unwrap().recalled.is_none());
        assert!(overlay.take_request().is_none());
    }

    fn completion_match(text: &str) -> CompletionMatch {
        CompletionMatch {
            text: text.into(),
            tooltip: None,
        }
    }

    #[test]
    fn a_command_completion_applies_and_cycles() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "/he");
        assert_eq!(overlay.take_request(), None);
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(
            overlay.take_request(),
            Some(Send::TabComplete {
                id: 0,
                text: "/he".into()
            })
        );
        overlay.completions(&CommandCompletions {
            transaction_id: 0,
            start: 1,
            length: 2,
            matches: vec![completion_match("help"), completion_match("hero")],
        });
        let line = |overlay: &ChatOverlay| overlay.input.as_ref().unwrap().edit.text();
        assert_eq!(line(&overlay), "/he");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(line(&overlay), "/help");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(line(&overlay), "/hero");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(line(&overlay), "/help");
        overlay.key(KeyCode::Tab, None, false, true, false);
        assert_eq!(line(&overlay), "/hero");
        press(&mut overlay, KeyCode::ArrowUp);
        assert_eq!(line(&overlay), "/hero");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(line(&overlay), "/help");
        assert!(!press(&mut overlay, KeyCode::Escape).closed);
        assert!(press(&mut overlay, KeyCode::Escape).closed);
    }

    #[test]
    fn a_command_tree_opens_the_list_while_typing() {
        let mut overlay = open_overlay();
        let word = |name: &str, children: Vec<i32>| CommandNode {
            kind: u8::from(!name.is_empty()),
            executable: true,
            restricted: false,
            children,
            redirect: None,
            name: (!name.is_empty()).then(|| name.to_string()),
            parser: None,
            properties: mako_protocol::v774::play::CommandProperties::None,
            suggestion: None,
        };
        let nodes = vec![
            word("", vec![1, 2]),
            word("say", vec![]),
            word("seed", vec![]),
        ];
        overlay.set_commands(nodes, 0, &RegistryLookups::empty(), &BlockRegistry::empty());
        type_text(&mut overlay, "/s");
        let items = |overlay: &ChatOverlay| {
            let list = overlay.input.as_ref().unwrap().list.as_ref();
            list.map(|list| list.items.clone())
        };
        assert_eq!(items(&overlay), Some(vec!["say".into(), "seed".into()]));
        press(&mut overlay, KeyCode::ArrowDown);
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/seed");
        press(&mut overlay, KeyCode::Backspace);
        assert_eq!(items(&overlay), Some(vec!["seed".into()]));
        type_text(&mut overlay, "x");
        assert_eq!(items(&overlay), None);
        assert_eq!(overlay.take_request(), None);
    }

    /// Real frames (oracle run 51201583581, `gam` and `give`): the lines above the box wait for the
    /// list to close.
    #[test]
    fn a_closed_list_makes_room_for_the_usage() {
        let mut overlay = open_overlay();
        let nodes = crate::v774_command_line::nodes_from_json(&serde_json::json!([
            {"name": "", "children": [1, 3]},
            {"name": "gamemode", "children": [2]},
            {"name": "gamemode", "parser": 42, "run": true},
            {"name": "gamerule"}
        ]));
        overlay.set_commands(nodes, 0, &RegistryLookups::empty(), &BlockRegistry::empty());
        type_text(&mut overlay, "/gamemode ");
        let mut ui = Ui::new();
        let now = Instant::now();
        draw(&mut overlay, &mut ui, now);
        assert!(overlay.input.as_ref().unwrap().list.is_some());
        press(&mut overlay, KeyCode::Escape);
        draw(&mut overlay, &mut ui, now);
        let input = overlay.input.as_ref().unwrap();
        let (_, _, offered, command) = input.command.as_ref().unwrap();
        assert!(input.list.is_none() && *offered);
        let usage = Hint::Usage {
            at: 10,
            lines: vec!["<gamemode>".into()],
        };
        assert_eq!(command.hint, Some(usage));
    }

    #[test]
    fn an_edit_invalidates_the_cycle_and_restarts_completion() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "/he");
        press(&mut overlay, KeyCode::Tab);
        overlay.completions(&CommandCompletions {
            transaction_id: 0,
            start: 1,
            length: 2,
            matches: vec![completion_match("help")],
        });
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/help");
        press(&mut overlay, KeyCode::Backspace);
        overlay.take_request();
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(
            overlay.take_request(),
            Some(Send::TabComplete {
                id: 1,
                text: "/hel".into()
            })
        );
    }

    #[test]
    fn stale_and_hostile_completions_are_dropped() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "/he");
        press(&mut overlay, KeyCode::Tab);
        for (id, start, length) in [(9, 1, 2), (0, -1, 2), (0, 2, 99), (0, 1, 3)] {
            overlay.completions(&CommandCompletions {
                transaction_id: id,
                start,
                length,
                matches: vec![completion_match("help")],
            });
            assert!(overlay.input.as_ref().unwrap().list.is_none());
        }
    }

    #[test]
    fn server_suggestions_complete_plain_chat_words() {
        let mut overlay = open_overlay();
        overlay.chat_suggestions(&ChatSuggestions {
            action: CHAT_SUGGESTION_SET,
            entries: vec!["Alex".into(), "Steve".into(), "Steven".into()],
        });
        type_text(&mut overlay, "hi st");
        press(&mut overlay, KeyCode::Tab);
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "hi Steve");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "hi Steven");
        overlay.chat_suggestions(&ChatSuggestions {
            action: CHAT_SUGGESTION_REMOVE,
            entries: vec!["Steve".into(), "Steven".into()],
        });
        press(&mut overlay, KeyCode::Backspace);
        type_text(&mut overlay, "a");
        press(&mut overlay, KeyCode::Tab);
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "hi Stevea");
    }

    #[test]
    fn tab_on_an_empty_line_does_nothing() {
        let mut overlay = open_overlay();
        let outcome = press(&mut overlay, KeyCode::Tab);
        assert_eq!(outcome.send, None);
        assert!(!outcome.closed);
    }

    #[test]
    fn the_action_bar_mod_takes_the_line_from_the_chat() {
        let now = Instant::now();
        let mut overlay = open_overlay();
        overlay.system(
            &compound(vec![("text", text("hi")), ("color", text("red"))]),
            true,
            now,
        );
        let line = overlay.action_line(now).unwrap();
        assert_eq!((line.spans[0].text.as_str(), line.alpha), ("hi", 1.0));
        assert!(overlay.action_line(now + ACTION_BAR_SHOW).is_none());
    }

    /// The recorded frames show 0.988 of these colours.
    #[test]
    fn the_now_playing_line_has_the_recorded_colours() {
        for (left, real) in [
            (55.0, [151, 252, 44]),
            (50.0, [151, 252, 44]),
            (45.0, [151, 44, 108]),
            (40.0, [130, 44, 151]),
            (35.0, [66, 44, 151]),
            (30.0, [44, 86, 151]),
            (25.0, [44, 149, 151]),
            (20.0, [44, 151, 87]),
        ] {
            let ours = now_playing_color(left);
            for (shift, real) in [16, 8, 0].into_iter().zip(real) {
                let channel = (ours >> shift & 0xff) as i32;
                assert!((channel - real).abs() <= 4, "{left}: {ours:06x} {real}");
            }
        }
    }

    #[test]
    fn messages_fade_after_ten_seconds_unless_open() {
        let now = Instant::now();
        assert_eq!(ChatOverlay::fade_alpha(now, false, now), Some(1.0));
        assert_eq!(
            ChatOverlay::fade_alpha(now, false, now + Duration::from_millis(9000)),
            Some(1.0)
        );
        assert_eq!(
            ChatOverlay::fade_alpha(now, false, now + Duration::from_millis(9500)),
            Some(0.25)
        );
        assert_eq!(
            ChatOverlay::fade_alpha(now, false, now + Duration::from_millis(9950)),
            None
        );
        assert_eq!(ChatOverlay::fade_alpha(now, false, now + CHAT_SHOW), None);
        assert_eq!(
            ChatOverlay::fade_alpha(now, true, now + CHAT_SHOW * 2),
            Some(1.0)
        );
    }

    fn line_texts(overlay: &ChatOverlay) -> Vec<String> {
        overlay
            .lines
            .iter()
            .map(|line| spans_plain(&line.pieces))
            .collect()
    }

    fn draw(overlay: &mut ChatOverlay, ui: &mut Ui, now: Instant) {
        ui.begin(1280, 720, 3.0);
        overlay.draw(ui, now, (-1.0, -1.0));
    }

    #[test]
    fn a_scrolled_chat_keeps_its_place_when_a_line_arrives() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        for i in 0..50 {
            overlay.system(&text(&format!("m{i}")), false, now);
        }
        let mut ui = Ui::new();
        overlay.open("", now);
        draw(&mut overlay, &mut ui, now);
        overlay.wheel(1, false);
        overlay.wheel(3, true);
        assert_eq!((overlay.scrolled, overlay.unseen), (8, false));
        overlay.system(&text("new"), false, now);
        draw(&mut overlay, &mut ui, now);
        assert_eq!((overlay.scrolled, overlay.unseen), (9, true));
        overlay.wheel(-1, false);
        overlay.wheel(-1, false);
        assert_eq!((overlay.scrolled, overlay.unseen), (0, false));
        // 51 rows, 20 shown.
        for _ in 0..9 {
            overlay.wheel(1, false);
        }
        assert_eq!(overlay.scrolled, 31);
        assert_eq!(scrollbar(100, 20, 0, 9), (36.0, 0.0));
        assert_eq!(scrollbar(100, 20, 80, 9), (36.0, 144.0));
    }

    #[test]
    fn system_chat_routes_between_the_list_and_the_action_bar() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        overlay.system(&text("plain note"), false, now);
        overlay.system(&text("bar note"), true, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["plain note".to_string()]);
        assert!(overlay.action_bar.is_some());
        overlay.system(
            &compound(vec![("text", text("colored")), ("color", text("red"))]),
            false,
            now,
        );
        draw(&mut overlay, &mut ui, now);
        assert_eq!(
            line_texts(&overlay),
            vec!["plain note".to_string(), "colored".to_string()]
        );
        let last = overlay.lines.back().unwrap();
        assert_eq!(last.pieces[0].color, 0xff5555);
    }

    #[test]
    fn the_line_history_is_capped() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        for i in 0..(MAX_LINES + 30) {
            overlay.system(&text(&format!("m{i}")), false, now);
        }
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(overlay.lines.len(), MAX_LINES);
        assert_eq!(
            line_texts(&overlay).last().unwrap(),
            &format!("m{}", MAX_LINES + 29)
        );
    }

    #[test]
    fn long_messages_wrap_to_the_chat_width() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        overlay.system(&text(&"word ".repeat(80)), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert!(overlay.lines.len() > 1);
        for line in &overlay.lines {
            assert!(spans_width(&mut ui, &line.pieces) <= WRAP_WIDTH + TEXT_SIZE);
        }
    }

    #[test]
    fn drawing_emits_backgrounds_text_and_the_input_strip() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        overlay.system(&text("hello"), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        let closed_quads = ui.vertex_count() / 4;
        assert!(closed_quads >= 2);
        overlay.open("", now);
        draw(&mut overlay, &mut ui, now);
        assert!(ui.vertex_count() / 4 > closed_quads);
    }

    fn player_chat(message: &str) -> PlayerChat {
        PlayerChat {
            global_index: 0,
            sender: 0,
            index: 0,
            signature: None,
            plain_message: message.into(),
            timestamp: 0,
            salt: 0,
            previous_messages: Vec::new(),
            unsigned_content: None,
            filter_mask: FilterMask::PassThrough,
            chat_type: ChatTypeBound {
                chat_type: ChatTypeHolder::Registry(0),
                name: compound(vec![("text", text("Steve")), ("color", text("green"))]),
                target_name: None,
            },
        }
    }

    #[test]
    fn player_chat_is_decorated_with_the_sender_name() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        overlay.player_chat(&player_chat("hi all"), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["<Steve> hi all".to_string()]);
        let pieces = &overlay.lines.back().unwrap().pieces;
        assert!(pieces.iter().any(|piece| piece.color == 0x55ff55));
        let mut filtered = player_chat("hidden");
        filtered.filter_mask = FilterMask::FullyFiltered;
        let count = overlay.lines.len();
        overlay.player_chat(&filtered, now);
        draw(&mut overlay, &mut ui, now);
        assert_eq!(overlay.lines.len(), count);
    }

    #[test]
    fn unsigned_content_replaces_the_message_body() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        let mut chat = player_chat("raw");
        chat.unsigned_content = Some(compound(vec![
            ("text", text("styled body")),
            ("color", text("aqua")),
        ]));
        overlay.player_chat(&chat, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(
            line_texts(&overlay),
            vec!["<Steve> styled body".to_string()]
        );
        assert!(
            overlay
                .lines
                .back()
                .unwrap()
                .pieces
                .iter()
                .any(|p| p.color == 0x55ffff)
        );
    }

    fn registry_overlay() -> ChatOverlay {
        use mako_protocol::v774::configuration::RegistryEntry;

        let mut lang = lang();
        lang.insert(
            "commands.message.display.incoming".into(),
            "%s whispers to you: %s".into(),
        );
        lang.insert("custom.key".into(), "%s|%s|%s".into());
        let strings = |names: &[&str]| Nbt::List(names.iter().map(|name| text(name)).collect());
        let registry = Registry {
            id: "minecraft:chat_type".into(),
            entries: vec![
                RegistryEntry {
                    id: "minecraft:chat".into(),
                    data: Some(compound(vec![(
                        "chat",
                        compound(vec![
                            ("translation_key", text("chat.type.text")),
                            ("parameters", strings(&["sender", "content"])),
                        ]),
                    )])),
                },
                RegistryEntry {
                    id: "minecraft:msg_command_incoming".into(),
                    data: None,
                },
                RegistryEntry {
                    id: "example:custom".into(),
                    data: Some(compound(vec![(
                        "chat",
                        compound(vec![
                            ("translation_key", text("custom.key")),
                            ("parameters", strings(&["target", "content", "sender"])),
                            ("style", compound(vec![("color", text("gold"))])),
                        ]),
                    )])),
                },
                RegistryEntry {
                    id: "example:unknown".into(),
                    data: None,
                },
            ],
        };
        let mut overlay = ChatOverlay::new(lang);
        overlay.set_chat_formats(chat_formats(&registry));
        overlay
    }

    fn typed_chat(id: i32) -> PlayerChat {
        let mut chat = player_chat("hello");
        chat.chat_type.chat_type = ChatTypeHolder::Registry(id);
        chat.chat_type.target_name = Some(text("Alex"));
        chat
    }

    #[test]
    fn registry_chat_types_pick_their_translation_and_parameters() {
        let mut overlay = registry_overlay();
        let now = Instant::now();
        for id in [0, 1, 2, 3, 99, -1] {
            overlay.player_chat(&typed_chat(id), now);
        }
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(
            line_texts(&overlay),
            vec![
                "<Steve> hello".to_string(),
                "Steve whispers to you: hello".to_string(),
                "Alex|hello|Steve".to_string(),
                "<Steve> hello".to_string(),
                "<Steve> hello".to_string(),
                "<Steve> hello".to_string(),
            ]
        );
        let lines: Vec<_> = overlay.lines.iter().collect();
        // Steve is green by himself; the rest of a whisper is grey, all of it is italic.
        let whisper = &lines[1].pieces;
        assert!(whisper.iter().all(|piece| piece.marks == MARK_ITALIC));
        let grey = whisper.iter().filter(|piece| piece.color == GRAY);
        let grey: String = grey.map(|piece| piece.text.as_str()).collect();
        assert_eq!(grey, " whispers to you: hello");
        assert!(lines[2].pieces.iter().any(|piece| piece.color == 0xffaa00));
    }

    fn signed_chat(message: &str, seed: u8) -> PlayerChat {
        let mut chat = player_chat(message);
        chat.signature = Some(Box::new([seed; SIGNATURE_LEN]));
        chat
    }

    fn delete_packet(seed: u8) -> DeleteChat {
        DeleteChat {
            signature: PackedSignature::Full(Box::new([seed; SIGNATURE_LEN])),
        }
    }

    #[test]
    fn delete_chat_replaces_a_drawn_message_with_the_marker() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.player_chat(&signed_chat("keep", 1), now);
        overlay.player_chat(&signed_chat("remove", 2), now);
        overlay.player_chat(&player_chat("unsigned"), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        overlay.delete(&delete_packet(2));
        assert_eq!(
            line_texts(&overlay),
            vec![
                "<Steve> keep".to_string(),
                DELETED_TEXT.to_string(),
                "<Steve> unsigned".to_string(),
            ]
        );
        assert_eq!(overlay.lines[1].pieces[0].color, GRAY);
    }

    #[test]
    fn delete_chat_reaches_messages_that_are_not_wrapped_yet() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.player_chat(&signed_chat("gone soon", 4), now);
        overlay.delete(&delete_packet(4));
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec![DELETED_TEXT.to_string()]);
    }

    #[test]
    fn delete_chat_collapses_wrapped_lines_and_ignores_unknown_signatures() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.player_chat(&signed_chat(&"word ".repeat(80), 5), now);
        overlay.player_chat(&signed_chat("after", 6), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert!(overlay.lines.len() > 2);
        overlay.delete(&delete_packet(9));
        overlay.delete(&DeleteChat {
            signature: PackedSignature::Id(0),
        });
        assert!(overlay.lines.len() > 2);
        overlay.delete(&delete_packet(5));
        assert_eq!(
            line_texts(&overlay),
            vec![DELETED_TEXT.to_string(), "<Steve> after".to_string()]
        );
    }

    #[test]
    fn the_deleted_marker_uses_the_language_file_when_it_has_one() {
        let mut lang = lang();
        lang.insert(DELETED_KEY.into(), "Removed.".into());
        let mut overlay = ChatOverlay::new(lang);
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.player_chat(&signed_chat("x", 3), now);
        overlay.delete(&delete_packet(3));
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["Removed.".to_string()]);
    }

    #[test]
    fn default_chat_settings_keep_the_vanilla_look() {
        assert_eq!(
            ChatLook::from_options(&GameOptions::default()),
            ChatLook::default()
        );
    }

    #[test]
    fn text_backgrounds_leave_the_chat_only_when_asked() {
        use crate::v774_settings::Setting;
        let mut options = GameOptions::default();
        assert_eq!(ChatLook::from_options(&options).backdrop, None);
        options.modern.set(Setting::BackgroundForChatOnly, 0.0);
        options.modern.set(Setting::TextBackgroundOpacity, 0.9);
        assert_eq!(ChatLook::from_options(&options).backdrop, Some(0.9));
    }

    /// The colour of the first row background of a one line chat drawn with these options.
    fn first_background(options: &GameOptions) -> [f32; 4] {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        overlay.set_look(ChatLook::from_options(options));
        let now = Instant::now();
        overlay.system(&text("hello"), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        ui.vertex_color(0).unwrap()
    }

    #[test]
    fn background_opacity_sets_the_row_background_alpha() {
        use crate::v774_settings::Setting;
        let mut options = GameOptions::default();
        let default = first_background(&options);
        assert!((default[3] - 0.5).abs() < 1e-4);
        options.modern.set(Setting::TextBackgroundOpacity, 0.25);
        let quarter = first_background(&options);
        assert!((quarter[3] - 0.25).abs() < 1e-4);
        options.modern.set(Setting::TextBackgroundOpacity, 0.0);
        assert_eq!(ChatLook::from_options(&options).background_alpha, 0.0);
        // Chat Opacity is the text alpha: 0.1 + 0.9 * opacity.
        options.chat_opacity = 0.0;
        assert!((ChatLook::from_options(&options).text_alpha - 0.1).abs() < 1e-6);
        options.chat_opacity = 1.0;
        assert!((ChatLook::from_options(&options).text_alpha - 1.0).abs() < 1e-6);
    }

    #[test]
    fn text_size_scales_the_chat_around_its_bottom_left() {
        let mut options = GameOptions::default();
        let look = ChatLook::from_options(&options);
        assert_eq!(look.scale, 1.0);
        let draw_text = |options: &GameOptions, line: &str| {
            let mut overlay = ChatOverlay::new(lang());
            overlay.set_chat_session(0, true);
            overlay.set_look(ChatLook::from_options(options));
            let now = Instant::now();
            overlay.system(&text(line), false, now);
            let mut ui = Ui::new();
            ui.begin(1280, 720, 3.0);
            overlay.draw(&mut ui, now, (-1.0, -1.0));
            ui.extent_since(0).unwrap()
        };
        let draw_rows = |options: &GameOptions| draw_text(options, "hello");
        let full = draw_rows(&options);
        options.chat_scale = 0.5;
        let half = draw_rows(&options);
        // The row background is the widest and tallest thing drawn: width 320 and 9 high.
        assert!((full[2] - 332.0).abs() < 1.5, "{full:?}");
        // 320 / 0.5 + 12 chat pixels at half size: 326 on screen.
        assert!((half[2] - 326.0).abs() < 1.5, "{half:?}");
        assert!((half[3] - full[3] / 2.0).abs() < 1.0, "{half:?} {full:?}");
        // Bottom left stays put.
        assert!((half[1] + half[3] - (full[1] + full[3])).abs() < 1.0);
        assert!((half[0] - full[0]).abs() < 1.0);
        // 200 GUI px above the bottom is 266.67 chat pixels: the rows end at 266, so 199.5.
        options.chat_scale = 0.75;
        let three_quarters = draw_text(&options, " ");
        assert!(
            // 266 chat pixels are screen pixel 598.5, snapped to 599.
            (three_quarters[1] + three_quarters[3] - 599.0 / 3.0).abs() < 0.01,
            "{three_quarters:?}"
        );
        options.chat_scale = 0.0;
        assert_eq!(ChatLook::from_options(&options).scale, 0.0);
        options.chat_scale = f32::NAN;
        assert_eq!(ChatLook::from_options(&options).scale, 1.0);
    }

    #[test]
    fn a_wrap_at_half_size_fits_twice_the_width() {
        let mut options = GameOptions::default();
        options.chat_scale = 0.5;
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        overlay.set_look(ChatLook::from_options(&options));
        let now = Instant::now();
        overlay.system(&text(&"word ".repeat(80)), false, now);
        let mut full = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        full.system(&text(&"word ".repeat(80)), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        draw(&mut full, &mut ui, now);
        assert!(overlay.lines.len() < full.lines.len());
    }

    #[test]
    fn chat_delay_lets_one_player_message_through_at_a_time() {
        use crate::v774_settings::Setting;
        let mut options = GameOptions::default();
        options.modern.set(Setting::ChatDelay, 2.0);
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        overlay.set_look(ChatLook::from_options(&options));
        assert_eq!(overlay.look.delay, Duration::from_secs(2));
        let now = Instant::now();
        overlay.player_chat(&player_chat("one"), now);
        overlay.player_chat(&player_chat("two"), now);
        overlay.player_chat(&player_chat("three"), now);
        overlay.system(&text("system"), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now + Duration::from_millis(1900));
        assert_eq!(overlay.lines.len(), 2);
        assert_eq!(overlay.delayed.len(), 2);
        assert_eq!(
            overlay.queue_label.as_ref().unwrap().1.text,
            "[+2 pending line(s)]"
        );
        let later = now + Duration::from_secs(2);
        draw(&mut overlay, &mut ui, later);
        assert_eq!(overlay.delayed.len(), 1);
        // The fade starts when it shows, not when it arrived.
        assert_eq!(overlay.lines.back().unwrap().at, later);
    }

    #[test]
    fn a_click_on_the_pending_row_shows_the_next_message() {
        use crate::v774_settings::Setting;
        let mut options = GameOptions::default();
        options.modern.set(Setting::ChatDelay, 6.0);
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        overlay.set_look(ChatLook::from_options(&options));
        let now = Instant::now();
        overlay.player_chat(&player_chat("one"), now);
        overlay.player_chat(&player_chat("two"), now);
        overlay.open("", now);
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        overlay.draw(&mut ui, now, (20.0, 204.0));
        overlay.press((20.0, 204.0), false);
        assert!(overlay.delayed.is_empty());
    }

    #[test]
    fn commands_only_drops_player_chat_and_hidden_draws_nothing() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let mut options = GameOptions::default();
        options.chat_visibility = ChatVisibility::CommandsOnly;
        overlay.set_look(ChatLook::from_options(&options));
        let now = Instant::now();
        overlay.player_chat(&player_chat("hi all"), now);
        overlay.system(&text("server note"), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["server note".to_string()]);
    }

    fn event_component(text_value: &str, action: &str, key: &str, value: &str) -> Nbt {
        compound(vec![
            ("text", text(text_value)),
            (
                "click_event",
                compound(vec![("action", text(action)), (key, text(value))]),
            ),
        ])
    }

    fn draw_at(overlay: &mut ChatOverlay, ui: &mut Ui, now: Instant, cursor: (f32, f32)) {
        ui.begin(1280, 720, 3.0);
        overlay.draw(ui, now, cursor);
    }

    const ROW_BOTTOM: f32 = 240.0 - BOTTOM_MARGIN;

    fn row_y(row: usize) -> f32 {
        ROW_BOTTOM - (row as f32 + 0.5) * LINE
    }

    #[test]
    fn the_cursor_picks_the_text_run_it_is_over() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        let message = compound(vec![
            ("text", text("ab")),
            (
                "extra",
                Nbt::List(vec![event_component("cd", "run_command", "command", "/go")]),
            ),
        ]);
        overlay.system(&message, false, now);
        overlay.open("", now);
        let mut ui = Ui::new();
        draw_at(&mut overlay, &mut ui, now, (0.0, 0.0));
        let ab = ui.text_width("ab", TEXT_SIZE, Weight::Regular);
        let cd = ui.text_width("cd", TEXT_SIZE, Weight::Regular);
        let y = row_y(0);
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + ab - 0.5, y));
        assert!(overlay.hover.is_none());
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + ab + 0.5, y));
        assert!(overlay.hover.is_some());
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + ab + cd + 0.5, y));
        assert!(overlay.hover.is_none());
        draw_at(
            &mut overlay,
            &mut ui,
            now,
            (TEXT_ORIGIN + ab + 0.5, y - LINE),
        );
        assert!(overlay.hover.is_none());
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + ab + 0.5, y));
        let outcome = overlay.press((TEXT_ORIGIN + ab + 0.5, y), false);
        // No command tree, so it asks.
        assert_eq!(outcome.ask_command, Some((Doubt::Unknown, "go".into())));
    }

    #[test]
    fn wrapped_lines_keep_the_event_on_every_row() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        let long = "word ".repeat(80);
        overlay.system(
            &event_component(&long, "copy_to_clipboard", "value", "x"),
            false,
            now,
        );
        overlay.open("", now);
        let mut ui = Ui::new();
        draw_at(&mut overlay, &mut ui, now, (0.0, 0.0));
        assert!(overlay.lines.len() > 2);
        for row in 0..3 {
            draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + 1.0, row_y(row)));
            assert!(overlay.hover.is_some(), "row {row}");
        }
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + 1.0, row_y(0)));
        assert!(overlay.hover.is_some());
    }

    #[test]
    fn a_closed_chat_has_nothing_to_hover() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.system(
            &event_component("hi", "run_command", "command", "go"),
            false,
            now,
        );
        let mut ui = Ui::new();
        draw_at(
            &mut overlay,
            &mut ui,
            now,
            (TEXT_ORIGIN + 1.0, 240.0 - BOTTOM_MARGIN - 4.0),
        );
        assert!(overlay.hover.is_none());
        assert_eq!(overlay.press((3.0, 3.0), false), ClickOutcome::default());
    }

    #[test]
    fn suggest_command_fills_the_input() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.system(
            &event_component("hi", "suggest_command", "command", "/msg Bob "),
            false,
            now,
        );
        overlay.open("", now);
        let mut ui = Ui::new();
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + 1.0, row_y(0)));
        assert_eq!(
            overlay.press((TEXT_ORIGIN + 1.0, row_y(0)), false),
            ClickOutcome::default()
        );
        let sent = overlay.key(KeyCode::Enter, None, false, false, false);
        assert_eq!(sent.send, Some(Send::Command("msg Bob".into())));
    }

    /// The cases and results of the real run 51207127476 (scene `1.21.11-shots-insertion`).
    #[test]
    fn a_shift_click_inserts_the_insertion_and_skips_the_click_event() {
        let insertion = |value: &str| ("insertion", text(value));
        let click = |value: &str| {
            let suggest = vec![
                ("action", text("suggest_command")),
                ("command", text(value)),
            ];
            ("click_event", compound(suggest))
        };
        let long: String = (0..80).map(|n| format!("{n:03} ")).collect();
        let cases = [
            (vec![insertion("Hello")], "abcHellof"),
            (vec![insertion("both"), click("SUGGESTED")], "abcbothf"),
            (vec![click("CLICKED")], "abcdef"),
            (vec![insertion(""), click("EMPTY")], "abcdef"),
            (
                vec![insertion("a\nb\u{a7}cc\td\u{1f600}e")],
                "abcabccd\u{1f600}ef",
            ),
            (vec![insertion(&long)], &format!("abc{}f", &long[..252])),
        ];
        for (fields, expected) in cases {
            let mut overlay = open_overlay();
            let mut ui = Ui::new();
            ui.begin(500, 300, 1.0);
            let now = Instant::now();
            let component = compound([vec![("text", text("[Row]"))], fields].concat());
            overlay.system(&component, false, now);
            type_text(&mut overlay, "abcdef");
            overlay.key(KeyCode::ArrowLeft, None, false, false, false);
            overlay.key(KeyCode::ArrowLeft, None, false, true, false);
            overlay.key(KeyCode::ArrowLeft, None, false, true, false);
            let cursor = (10.0, row_y(0));
            draw_at(&mut overlay, &mut ui, now, cursor);
            assert!(ui.typing().is_some());
            assert_eq!(overlay.press(cursor, true), ClickOutcome::default());
            assert_eq!(overlay.input.as_ref().unwrap().edit.text(), expected);
        }
    }

    /// The outcome of a click on a chat line with this event.
    fn click(event: &Nbt, tree: &[CommandNode]) -> ClickOutcome {
        click_with(ChatLook::default(), event, tree)
    }

    fn click_with(look: ChatLook, event: &Nbt, tree: &[CommandNode]) -> ClickOutcome {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_look(look);
        overlay.set_chat_session(0, true);
        overlay.set_commands(
            tree.to_vec(),
            0,
            &RegistryLookups::empty(),
            &BlockRegistry::empty(),
        );
        let now = Instant::now();
        overlay.system(event, false, now);
        overlay.open("", now);
        let mut ui = Ui::new();
        let at = (TEXT_ORIGIN + 1.0, row_y(0));
        draw_at(&mut overlay, &mut ui, now, at);
        let outcome = overlay.press(at, false);
        assert!(overlay.is_open());
        outcome
    }

    #[test]
    fn open_url_asks_before_anything_opens() {
        let url = "https://example.com/a";
        let outcome = click(&event_component("link", "open_url", "url", url), &[]);
        assert_eq!(outcome.ask_url.as_deref(), Some(url));
        let file = event_component("x", "open_url", "url", "file:///etc/passwd");
        assert_eq!(click(&file, &[]), ClickOutcome::default());
    }

    #[test]
    fn the_web_links_options_stop_the_link_or_skip_the_question() {
        let url = "https://example.com/a";
        let event = event_component("link", "open_url", "url", url);
        let look = |links, prompt| {
            let mut options = GameOptions::default();
            options.chat_links = links;
            options.chat_links_prompt = prompt;
            ChatLook::from_options(&options)
        };
        assert_eq!(
            click_with(look(false, true), &event, &[]),
            ClickOutcome::default()
        );
        let outcome = click_with(look(true, false), &event, &[]);
        assert_eq!(
            (outcome.open_url.as_deref(), outcome.ask_url),
            (Some(url), None)
        );
    }

    /// Recorded from the real client (`1.21.11-chat-clicks`, oracle run 52118228429).
    #[test]
    fn a_clicked_command_runs_only_when_nothing_speaks_against_it() {
        let mut tree = crate::v774_command_line::nodes_from_json(&serde_json::json!([
            {"name": "", "children": [1, 3, 5]},
            {"name": "help", "run": true, "children": [2]},
            {"name": "command", "parser": 5, "run": true},
            {"name": "gamemode", "children": [4]},
            {"name": "gamemode", "parser": 42, "run": true},
            {"name": "say", "children": [6]},
            {"name": "message", "parser": 20, "run": true}
        ]));
        tree[3].restricted = true;
        tree[5].restricted = true;
        let run = |command: &str| {
            let event = event_component("x", "run_command", "command", command);
            let outcome = click(&event, &tree);
            (outcome.send, outcome.ask_command)
        };
        for command in ["help", "/help"] {
            assert_eq!(run(command), (Some(Send::Command("help".into())), None));
        }
        for (command, doubt, rest) in [
            ("gamemode creative", Doubt::Elevated, "gamemode creative"),
            ("nothing here", Doubt::Unknown, "nothing here"),
            ("/say hi", Doubt::Signed, "say hi"),
            ("  help", Doubt::Unknown, "  help"),
            ("", Doubt::Unknown, ""),
            ("/", Doubt::Unknown, ""),
            ("//help", Doubt::Unknown, "/help"),
        ] {
            assert_eq!(
                run(command),
                (None, Some((doubt, rest.into()))),
                "{command}"
            );
        }
    }

    #[test]
    fn custom_clicks_and_dialogs_leave_the_chat_open() {
        let event = |action: &str, rest: Vec<(&str, Nbt)>| {
            let mut event = vec![("action", text(action))];
            event.extend(rest);
            compound(vec![("text", text("x")), ("click_event", compound(event))])
        };
        let custom = event(
            "custom",
            vec![("id", text("plain")), ("payload", text("a"))],
        );
        let expected = CustomClickAction {
            id: "minecraft:plain".into(),
            payload: Some(text("a")),
        };
        assert_eq!(click(&custom, &[]).custom, Some(expected));
        let links = text("minecraft:server_links");
        let dialog = event("show_dialog", vec![("dialog", links.clone())]);
        assert_eq!(click(&dialog, &[]).dialog, Some(links));
    }

    #[test]
    fn hover_tooltips_draw_once_and_reuse_their_layout() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        let message = compound(vec![
            ("text", text("tip")),
            (
                "hover_event",
                compound(vec![
                    ("action", text("show_text")),
                    ("value", text("hello")),
                ]),
            ),
        ]);
        overlay.system(&message, false, now);
        overlay.open("", now);
        let mut ui = Ui::new();
        let at = (TEXT_ORIGIN + 1.0, row_y(0));
        draw_at(&mut overlay, &mut ui, now, (0.0, 0.0));
        let quiet = ui.vertex_count();
        draw_at(&mut overlay, &mut ui, now, at);
        assert!(ui.vertex_count() > quiet);
        let first = Arc::as_ptr(&overlay.hover_layout.as_ref().unwrap().events);
        draw_at(&mut overlay, &mut ui, now, at);
        assert_eq!(
            first,
            Arc::as_ptr(&overlay.hover_layout.as_ref().unwrap().events)
        );
    }

    #[test]
    fn enforced_secure_chat_replaces_unsigned_text_with_the_validation_error() {
        let now = Instant::now();
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_enforce_secure_chat(true);
        overlay.player_chat(&player_chat("hello"), now);
        overlay.player_chat(&signed_chat("signed", 1), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(
            line_texts(&overlay),
            vec![
                "<Steve> Chat validation error".to_string(),
                "<Steve> signed".to_string()
            ]
        );
    }

    #[test]
    fn lines_nobody_signed_carry_the_grey_bar_except_the_hosts_own() {
        let now = Instant::now();
        let mut overlay = ChatOverlay::new(lang());
        let bars = |overlay: &mut ChatOverlay| {
            overlay.player_chat(&player_chat("unsigned"), now);
            overlay.player_chat(&signed_chat("signed", 1), now);
            let mut ui = Ui::new();
            draw(overlay, &mut ui, now);
            let bars: Vec<bool> = overlay.lines.iter().map(|line| line.server).collect();
            overlay.lines.clear();
            bars
        };
        assert_eq!(bars(&mut overlay), [true, false]);
        overlay.set_player(Some(player_chat("").sender), true);
        assert_eq!(bars(&mut overlay), [false, false]);
        overlay.set_player(Some(player_chat("").sender + 1), true);
        assert_eq!(bars(&mut overlay), [true, false]);
    }

    #[test]
    fn only_show_secure_chat_leaves_out_what_others_did_not_sign() {
        let now = Instant::now();
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_look(ChatLook {
            only_secure: true,
            ..ChatLook::default()
        });
        let steve = player_chat("").sender;
        let mut changed = signed_chat("changed", 4);
        changed.unsigned_content = Some(Nbt::String("something else".into()));
        overlay.player_chat(&signed_chat("no session", 1), now);
        overlay.set_chat_session(steve, true);
        overlay.player_chat(&player_chat("unsigned"), now);
        overlay.player_chat(&changed, now);
        overlay.player_chat(&signed_chat("signed", 2), now);
        overlay.set_player(Some(steve), false);
        overlay.player_chat(&player_chat("mine"), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        let mut shown = line_texts(&overlay);
        shown.sort();
        assert_eq!(shown, ["<Steve> mine", "<Steve> signed"]);
    }

    /// The other ways to touch a draft are in `chat_drafts_1211`.
    #[test]
    fn a_click_into_the_box_takes_a_draft_as_typed() {
        let now = Instant::now();
        let mut overlay = open_overlay();
        for clicked in [false, true] {
            type_text(&mut overlay, "ab");
            overlay.put_away();
            overlay.open("", now);
            let mut ui = Ui::new();
            draw(&mut overlay, &mut ui, now);
            if clicked {
                let [x, y, ..] = overlay.input_rect.unwrap();
                overlay.press((x + 1.0, y + 1.0), false);
            }
            press(&mut overlay, KeyCode::Backspace);
            assert_eq!(
                overlay.typed().as_deref(),
                Some(if clicked { "a" } else { "" })
            );
        }
    }

    #[test]
    fn delete_chat_ignores_players_without_a_chat_session() {
        let now = Instant::now();
        let mut overlay = ChatOverlay::new(lang());
        overlay.player_chat(&signed_chat("stays", 3), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        overlay.delete(&delete_packet(3));
        assert_eq!(line_texts(&overlay), vec!["<Steve> stays".to_string()]);
    }

    #[test]
    fn tooltip_boxes_match_the_real_client() {
        let screen = (427.0, 240.0);
        let cursor = (213.0, 120.0);
        // One line, as over an item: 16 high around text at the cursor plus (12, -12).
        assert_eq!(
            tooltip_rect(52.0, 1, 0.0, cursor, screen),
            (221.0, 104.0, 60.0, 16.0)
        );
        // Three and four lines: the enchanting offers' 38 and 48.
        assert_eq!(tooltip_rect(52.0, 3, 0.0, cursor, screen).3, 38.0);
        assert_eq!(tooltip_rect(52.0, 4, 0.0, cursor, screen).3, 48.0);
        // No room on the right: left of the cursor.
        assert_eq!(tooltip_rect(100.0, 1, 0.0, (400.0, 120.0), screen).0, 284.0);
        // Never below 3 from the bottom.
        assert_eq!(tooltip_rect(52.0, 4, 0.0, (100.0, 235.0), screen).1, 193.0);
    }
}
