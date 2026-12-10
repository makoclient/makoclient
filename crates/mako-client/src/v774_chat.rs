use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use mako_inventory::text_edit::TextEdit;
use mako_protocol::Error;
use mako_protocol::v774::PlaySender;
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
use mako_render::{Color, Ui, Weight, rgb, rgba};
use winit::keyboard::KeyCode;

use crate::chat_history::ChatHistory;
use crate::clipboard::SystemClipboard;
use crate::text_field;

const MAX_DEPTH: usize = 32;
const MAX_CHAT_FORMATS: usize = 256;
const SENDER: i32 = 0;
const TARGET: i32 = 1;
const CONTENT: i32 = 2;
const GRAY: u32 = 0xaaaaaa;
const DELETED_KEY: &str = "chat.deleted_marker";
const DELETED_TEXT: &str = "This chat message has been deleted by the server.";
const MAX_SPANS: usize = 256;
const MAX_LINES: usize = 100;
const MAX_MESSAGES: usize = 256;
const MAX_VISIBLE_CLOSED: usize = 10;
const MAX_VISIBLE_OPEN: usize = 20;
const MAX_SUGGESTIONS_SHOWN: usize = 10;
const MAX_SERVER_SUGGESTIONS: usize = 4096;

const CHAT_SHOW: Duration = Duration::from_secs(10);
const ACTION_BAR_SHOW: Duration = Duration::from_secs(3);
const LINE: f32 = 9.0;
const TEXT_SIZE: f32 = 8.0;
const TEXT_LEFT: f32 = 2.0;
const INPUT_LEFT: f32 = 4.0;
const WRAP_WIDTH: f32 = 316.0;
const BACKGROUND_WIDTH: f32 = 320.0;
const BOTTOM_MARGIN: f32 = 28.0;
const INPUT_STRIP_HEIGHT: f32 = 14.0;
const INPUT_STRIP_GAP: f32 = 4.0;
const ACTION_BAR_BOTTOM: f32 = 68.0;
const WHITE: u32 = 0xffffff;

const NAMED: [(&str, char, u32); 16] = [
    ("black", '0', 0x000000),
    ("dark_blue", '1', 0x0000aa),
    ("dark_green", '2', 0x00aa00),
    ("dark_aqua", '3', 0x00aaaa),
    ("dark_red", '4', 0xaa0000),
    ("dark_purple", '5', 0xaa00aa),
    ("gold", '6', 0xffaa00),
    ("gray", '7', 0xaaaaaa),
    ("dark_gray", '8', 0x555555),
    ("blue", '9', 0x5555ff),
    ("green", 'a', 0x55ff55),
    ("aqua", 'b', 0x55ffff),
    ("red", 'c', 0xff5555),
    ("light_purple", 'd', 0xff55ff),
    ("yellow", 'e', 0xffff55),
    ("white", 'f', 0xffffff),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatSpan {
    pub text: String,
    pub color: u32,
    pub bold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Style {
    color: u32,
    bold: bool,
}

const BASE: Style = Style {
    color: WHITE,
    bold: false,
};

fn style_of_span(span: &FlatSpan) -> Style {
    Style {
        color: span.color,
        bold: span.bold,
    }
}

fn named(name: &str) -> Option<u32> {
    if let Some(hex) = name.strip_prefix('#') {
        return u32::from_str_radix(hex, 16).ok().filter(|v| *v <= WHITE);
    }
    NAMED
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, _, c)| *c)
}

fn apply_code(code: char, state: Style, base: Style) -> Style {
    let code = code.to_ascii_lowercase();
    if let Some((_, _, hex)) = NAMED.iter().find(|(_, k, _)| *k == code) {
        return Style {
            color: *hex,
            bold: false,
        };
    }
    match code {
        'l' => Style {
            bold: true,
            ..state
        },
        'r' => base,
        _ => state,
    }
}

fn push_piece(text: &str, style: Style, out: &mut Vec<FlatSpan>) {
    if text.is_empty() || out.len() >= MAX_SPANS {
        return;
    }
    match out.last_mut() {
        Some(last) if last.color == style.color && last.bold == style.bold => {
            last.text.push_str(text);
        }
        _ => out.push(FlatSpan {
            text: text.to_string(),
            color: style.color,
            bold: style.bold,
        }),
    }
}

fn push_legacy(text: &str, base: Style, out: &mut Vec<FlatSpan>) {
    let mut state = base;
    let mut current = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{a7}' {
            current.push(c);
            continue;
        }
        let Some(code) = chars.next() else { break };
        let next = apply_code(code, state, base);
        if next != state {
            push_piece(&current, state, out);
            current.clear();
            state = next;
        }
    }
    push_piece(&current, state, out);
}

fn style_of(tag: &Nbt, inherited: Style) -> Style {
    let mut style = inherited;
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
    style
}

fn format_translation(
    pattern: &str,
    args: &[Vec<FlatSpan>],
    style: Style,
    out: &mut Vec<FlatSpan>,
) {
    let mut text = String::new();
    let mut next = 0usize;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            text.push(c);
            continue;
        }
        let mut digits = String::new();
        while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
            digits.push(*d);
            chars.next();
        }
        if !digits.is_empty() && chars.peek() == Some(&'$') {
            chars.next();
        }
        match chars.next() {
            Some('s') | Some('d') => {
                let index = digits
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| i.checked_sub(1))
                    .unwrap_or_else(|| {
                        next += 1;
                        next - 1
                    });
                if let Some(arg) = args.get(index) {
                    push_legacy(&text, style, out);
                    text.clear();
                    for span in arg {
                        push_piece(&span.text, style_of_span(span), out);
                    }
                }
            }
            Some('%') => text.push('%'),
            Some(other) => {
                text.push('%');
                text.push(other);
            }
            None => text.push('%'),
        }
    }
    push_legacy(&text, style, out);
}

fn walk(
    tag: &Nbt,
    inherited: Style,
    lang: &HashMap<String, String>,
    depth: usize,
    out: &mut Vec<FlatSpan>,
) {
    if depth > MAX_DEPTH || out.len() >= MAX_SPANS {
        return;
    }
    match tag {
        Nbt::String(text) => push_legacy(text, inherited, out),
        Nbt::List(items) => {
            for item in items {
                walk(item, inherited, lang, depth + 1, out);
            }
        }
        Nbt::Compound(_) => {
            let style = style_of(tag, inherited);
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
                match lang.get(key) {
                    Some(pattern) => format_translation(pattern, &args, style, out),
                    None => {
                        push_legacy(key, style, out);
                        for arg in &args {
                            push_piece(" ", style, out);
                            for span in arg {
                                push_piece(&span.text, style_of_span(span), out);
                            }
                        }
                    }
                }
            }
            if let Some(extra) = tag.get("extra") {
                walk(extra, style, lang, depth + 1, out);
            }
        }
        _ => {}
    }
}

pub fn flatten(tag: &Nbt, lang: &HashMap<String, String>) -> Vec<FlatSpan> {
    let mut out = Vec::new();
    walk(tag, BASE, lang, 0, &mut out);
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
    fn new(key: &str, parameters: &[i32], color: Option<u32>) -> Self {
        Self {
            key: key.into(),
            parameters: parameters.to_vec(),
            style: Style {
                color: color.unwrap_or(BASE.color),
                bold: false,
            },
        }
    }

    fn vanilla(name: &str) -> Option<Self> {
        Some(match name {
            "minecraft:chat" => Self::new("chat.type.text", &[SENDER, CONTENT], None),
            "minecraft:say_command" => {
                Self::new("chat.type.announcement", &[SENDER, CONTENT], None)
            }
            "minecraft:msg_command_incoming" => Self::new(
                "commands.message.display.incoming",
                &[SENDER, CONTENT],
                Some(GRAY),
            ),
            "minecraft:msg_command_outgoing" => Self::new(
                "commands.message.display.outgoing",
                &[TARGET, CONTENT],
                Some(GRAY),
            ),
            "minecraft:team_msg_command_incoming" => {
                Self::new("chat.type.team.text", &[TARGET, SENDER, CONTENT], None)
            }
            "minecraft:team_msg_command_outgoing" => {
                Self::new("chat.type.team.sent", &[TARGET, SENDER, CONTENT], None)
            }
            "minecraft:emote_command" => Self::new("chat.type.emote", &[SENDER, CONTENT], None),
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
            .map_or(BASE, |style| style_of(style, BASE));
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
                .unwrap_or_else(|| ChatFormat::new("chat.type.text", &[SENDER, CONTENT], None))
        })
        .collect()
}

fn decorate(
    bound: &ChatTypeBound,
    content: Vec<FlatSpan>,
    lang: &HashMap<String, String>,
    formats: &[ChatFormat],
) -> Vec<FlatSpan> {
    let sender = flatten(&bound.name, lang);
    let target = bound.target_name.as_ref().map(|name| flatten(name, lang));
    let (key, parameters, base) = match &bound.chat_type {
        ChatTypeHolder::Direct(direct) => (
            direct.chat.translation_key.as_str(),
            direct.chat.parameters.clone(),
            style_of(&direct.chat.style, BASE),
        ),
        ChatTypeHolder::Registry(id) => {
            match usize::try_from(*id).ok().and_then(|id| formats.get(id)) {
                Some(format) => (format.key.as_str(), format.parameters.clone(), format.style),
                None => ("chat.type.text", vec![SENDER, CONTENT], BASE),
            }
        }
    };
    let positional = |index: i32| -> Vec<FlatSpan> {
        match index {
            0 => sender.clone(),
            1 => target.clone().unwrap_or_default(),
            _ => content.clone(),
        }
    };
    let args: Vec<Vec<FlatSpan>> = parameters.iter().map(|&p| positional(p)).collect();
    let mut out = Vec::new();
    match lang.get(key) {
        Some(pattern) => format_translation(pattern, &args, base, &mut out),
        None => {
            push_piece("<", base, &mut out);
            for span in &sender {
                push_piece(&span.text, style_of_span(span), &mut out);
            }
            push_piece("> ", base, &mut out);
            for span in &content {
                push_piece(&span.text, style_of_span(span), &mut out);
            }
        }
    }
    out.retain(|span| !span.text.is_empty());
    out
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

struct Message {
    spans: Vec<FlatSpan>,
    signature: Option<Box<[u8; SIGNATURE_LEN]>>,
    at: Instant,
}

struct Line {
    pieces: Vec<FlatSpan>,
    signature: Option<Box<[u8; SIGNATURE_LEN]>>,
    at: Instant,
}

struct ActionBar {
    spans: Vec<FlatSpan>,
    at: Instant,
}

struct Completion {
    original: String,
    applied: String,
    start: usize,
    length: usize,
    matches: Vec<String>,
    index: usize,
}

impl Completion {
    fn apply(&mut self, edit: &mut TextEdit) {
        let text = replace_units(
            &self.original,
            self.start,
            self.length,
            &self.matches[self.index],
        );
        edit.set(&text);
        let cursor = char_index_at_units(&text, self.start + units_of(&self.matches[self.index]));
        edit.place_cursor(cursor.unwrap_or(edit.len()), false);
        self.applied = text;
    }

    fn cycle(&mut self, edit: &mut TextEdit, backwards: bool) {
        let len = self.matches.len();
        self.index = if backwards {
            (self.index + len - 1) % len
        } else {
            (self.index + 1) % len
        };
        self.apply(edit);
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

struct InputState {
    edit: TextEdit,
    opened_at: Instant,
    completion: Option<Completion>,
    pending: Option<(i32, String)>,
}

fn submit_line(history: &mut ChatHistory, input: &InputState) -> Option<Send> {
    let text = input.edit.text().trim().to_string();
    if text.is_empty() {
        return None;
    }
    history.push(&text);
    match text.strip_prefix('/') {
        Some(command) if !command.is_empty() => Some(Send::Command(command.to_string())),
        Some(_) => None,
        None => Some(Send::Message(text)),
    }
}

fn complete_locally(suggestions: &[String], input: &mut InputState) {
    let before = input.edit.before_cursor();
    let word_start = before.rfind(' ').map_or(0, |at| at + 1);
    let word = &before[word_start..];
    let lower = word.to_ascii_lowercase();
    let matches: Vec<String> = suggestions
        .iter()
        .filter(|entry| entry.to_ascii_lowercase().starts_with(&lower))
        .cloned()
        .collect();
    if matches.is_empty() {
        return;
    }
    let start = units_of(&before[..word_start]);
    let mut completion = Completion {
        original: input.edit.text(),
        applied: String::new(),
        start,
        length: units_of(word),
        matches,
        index: 0,
    };
    completion.apply(&mut input.edit);
    input.completion = Some(completion);
}

fn tab_key(
    next_id: &mut i32,
    suggestions: &[String],
    input: &mut InputState,
    backwards: bool,
) -> Option<Send> {
    if let Some(completion) = &mut input.completion
        && completion.applied == input.edit.text()
    {
        completion.cycle(&mut input.edit, backwards);
        return None;
    }
    input.completion = None;
    let before = input.edit.before_cursor();
    if before.is_empty() {
        return None;
    }
    if before.starts_with('/') {
        let id = *next_id;
        *next_id = next_id.wrapping_add(1);
        input.pending = Some((id, before.clone()));
        Some(Send::TabComplete { id, text: before })
    } else {
        complete_locally(suggestions, input);
        None
    }
}

pub struct ChatOverlay {
    lang: HashMap<String, String>,
    formats: Vec<ChatFormat>,
    messages: VecDeque<Message>,
    lines: VecDeque<Line>,
    action_bar: Option<ActionBar>,
    input: Option<InputState>,
    history: ChatHistory,
    clipboard: SystemClipboard,
    next_completion_id: i32,
    suggestions: Vec<String>,
}

impl ChatOverlay {
    pub fn new(lang: HashMap<String, String>) -> Self {
        Self {
            lang,
            formats: Vec::new(),
            messages: VecDeque::new(),
            lines: VecDeque::new(),
            action_bar: None,
            input: None,
            history: ChatHistory::default(),
            clipboard: SystemClipboard::new(),
            next_completion_id: 0,
            suggestions: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.input.is_some()
    }

    pub fn set_chat_formats(&mut self, formats: Vec<ChatFormat>) {
        self.formats = formats;
    }

    fn push(&mut self, spans: Vec<FlatSpan>, now: Instant) {
        self.push_signed(spans, None, now);
    }

    fn push_signed(
        &mut self,
        spans: Vec<FlatSpan>,
        signature: Option<Box<[u8; SIGNATURE_LEN]>>,
        now: Instant,
    ) {
        if spans.is_empty() {
            return;
        }
        self.messages.push_back(Message {
            spans,
            signature,
            at: now,
        });
        while self.messages.len() > MAX_MESSAGES {
            self.messages.pop_front();
        }
    }

    pub fn system(&mut self, content: &Nbt, action_bar: bool, now: Instant) {
        let spans = flatten(content, &self.lang);
        if spans.is_empty() {
            return;
        }
        if action_bar {
            self.action_bar = Some(ActionBar { spans, at: now });
        } else {
            self.push(spans, now);
        }
    }

    /// A line from the client itself (screenshot saved and the like), in white.
    pub fn local_message(&mut self, text: &str, now: Instant) {
        self.push(
            vec![FlatSpan {
                text: text.to_string(),
                color: 0xffffff,
                bold: false,
            }],
            now,
        );
    }

    pub fn player_chat(&mut self, chat: &PlayerChat, now: Instant) {
        if chat.filter_mask == FilterMask::FullyFiltered {
            return;
        }
        let content = match &chat.unsigned_content {
            Some(component) => flatten(component, &self.lang),
            None => flatten(&Nbt::String(chat.plain_message.clone()), &self.lang),
        };
        let spans = decorate(&chat.chat_type, content, &self.lang, &self.formats);
        self.push_signed(spans, chat.signature.clone(), now);
    }

    pub fn delete(&mut self, packet: &DeleteChat) {
        let PackedSignature::Full(signature) = &packet.signature else {
            return;
        };
        let marker = self.deleted_marker();
        let matches =
            |stored: &Option<Box<[u8; SIGNATURE_LEN]>>| stored.as_ref() == Some(signature);
        for message in &mut self.messages {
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
            text: text.into(),
            color: GRAY,
            bold: false,
        }]
    }

    pub fn disguised(&mut self, chat: &DisguisedChat, now: Instant) {
        let content = flatten(&chat.message, &self.lang);
        let spans = decorate(&chat.chat_type, content, &self.lang, &self.formats);
        self.push(spans, now);
    }

    pub fn set_action_bar(&mut self, text: &Nbt, now: Instant) {
        let spans = flatten(text, &self.lang);
        if !spans.is_empty() {
            self.action_bar = Some(ActionBar { spans, at: now });
        }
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
        let Some(input) = &mut self.input else {
            return;
        };
        let Some((id, original)) = input.pending.take() else {
            return;
        };
        if id != packet.transaction_id || input.edit.text() != original {
            return;
        }
        if packet.start < 0 || packet.length < 0 {
            return;
        }
        let (start, length) = (packet.start as usize, packet.length as usize);
        let total = units_of(&original);
        if start > total || length > total - start {
            return;
        }
        if char_index_at_units(&original, start).is_none()
            || char_index_at_units(&original, start + length).is_none()
        {
            return;
        }
        let matches: Vec<String> = packet.matches.iter().map(|m| m.text.clone()).collect();
        if matches.is_empty() {
            return;
        }
        let mut completion = Completion {
            original,
            applied: String::new(),
            start,
            length,
            matches,
            index: 0,
        };
        completion.apply(&mut input.edit);
        input.completion = Some(completion);
    }

    pub fn open(&mut self, prefix: &str, now: Instant) {
        let mut edit = TextEdit::new(MAX_CHAT_MESSAGE_CHARS);
        if !prefix.is_empty() {
            edit.insert(prefix);
        }
        self.history.reset();
        self.input = Some(InputState {
            edit,
            opened_at: now,
            completion: None,
            pending: None,
        });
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
        match code {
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
                outcome.send = tab_key(
                    &mut self.next_completion_id,
                    &self.suggestions,
                    input,
                    shift,
                );
            }
            KeyCode::ArrowUp if !repeat => {
                input.completion = None;
                let current = input.edit.text();
                if let Some(older) = self.history.older(&current) {
                    let older = older.to_string();
                    input.edit.set(&older);
                    input.edit.end(false);
                }
            }
            KeyCode::ArrowDown if !repeat => {
                input.completion = None;
                if let Some(newer) = self.history.newer() {
                    let newer = newer.to_string();
                    input.edit.set(&newer);
                    input.edit.end(false);
                }
            }
            _ => {
                input.completion = None;
                if let Some(edit_key) = text_field::edit_key(code, ctrl) {
                    input.edit.apply(edit_key, ctrl, shift, &mut self.clipboard);
                } else if code == KeyCode::Backspace {
                    input.edit.backspace(ctrl);
                } else if let Some(typed) = text {
                    input.edit.insert(typed);
                }
            }
        }
        if close {
            self.input = None;
        }
        outcome
    }

    fn wrap(&mut self, ui: &mut Ui) {
        while let Some(message) = self.messages.pop_front() {
            for pieces in wrap_spans(ui, &message.spans) {
                self.lines.push_back(Line {
                    pieces,
                    signature: message.signature.clone(),
                    at: message.at,
                });
            }
        }
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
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
        ui.text(pen, y, &piece.text, TEXT_SIZE, weight, color)
    }

    pub fn draw(&mut self, ui: &mut Ui, now: Instant) {
        self.wrap(ui);
        let (width, height) = ui.size();
        let open = self.input.is_some();
        let bottom = if open {
            height - INPUT_STRIP_HEIGHT - INPUT_STRIP_GAP
        } else {
            height - BOTTOM_MARGIN
        };
        let limit = if open {
            MAX_VISIBLE_OPEN
        } else {
            MAX_VISIBLE_CLOSED
        };
        for (row, line) in self.lines.iter().rev().take(limit).enumerate() {
            let Some(alpha) = Self::fade_alpha(line.at, open, now) else {
                continue;
            };
            let y = bottom - (row + 1) as f32 * LINE;
            ui.rect(
                0.0,
                y,
                BACKGROUND_WIDTH,
                LINE,
                rgba(0x000000, 0.5 * alpha),
                0.0,
            );
            let mut pen = TEXT_LEFT;
            for piece in &line.pieces {
                pen += Self::draw_piece(ui, pen, y, piece, alpha);
            }
        }
        if let Some(bar) = &self.action_bar
            && now.saturating_duration_since(bar.at) < ACTION_BAR_SHOW
        {
            let total = spans_width(ui, &bar.spans);
            let mut pen = ((width - total) / 2.0).max(0.0);
            let y = height - ACTION_BAR_BOTTOM;
            for piece in &bar.spans {
                pen += Self::draw_piece(ui, pen, y, piece, 1.0);
            }
        }
        let Some(input) = &self.input else {
            return;
        };
        let strip_top = height - INPUT_STRIP_HEIGHT;
        ui.rect(2.0, strip_top, width - 4.0, 12.0, rgba(0x000000, 0.5), 0.0);
        let text = input.edit.text();
        let y = strip_top + 2.0;
        ui.text(INPUT_LEFT, y, &text, TEXT_SIZE, Weight::Regular, rgb(WHITE));
        if text_field::blink(input.opened_at.elapsed().as_millis()) {
            let cursor_x =
                INPUT_LEFT + ui.text_width(&input.edit.before_cursor(), TEXT_SIZE, Weight::Regular);
            ui.text(cursor_x, y, "_", TEXT_SIZE, Weight::Regular, rgb(WHITE));
        }
        if let Some(completion) = &input.completion {
            for (row, entry) in completion
                .matches
                .iter()
                .take(MAX_SUGGESTIONS_SHOWN)
                .enumerate()
            {
                let line_y = strip_top - INPUT_STRIP_GAP - (row + 1) as f32 * LINE;
                let entry_width = ui.text_width(entry, TEXT_SIZE, Weight::Regular);
                ui.rect(
                    TEXT_LEFT,
                    line_y,
                    entry_width + 4.0,
                    LINE,
                    rgba(0x000000, 0.5),
                    0.0,
                );
                let (color, weight) = if row == completion.index {
                    (WHITE, Weight::SemiBold)
                } else {
                    (GRAY, Weight::Regular)
                };
                ui.text(INPUT_LEFT, line_y, entry, TEXT_SIZE, weight, rgb(color));
            }
        }
    }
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

fn spans_width(ui: &mut Ui, spans: &[FlatSpan]) -> f32 {
    spans
        .iter()
        .map(|piece| ui.text_width(&piece.text, TEXT_SIZE, weight_of(piece.bold)))
        .sum()
}

fn push_wrapped(piece: &mut String, span: &FlatSpan, lines: &mut [Vec<FlatSpan>]) {
    if piece.is_empty() {
        return;
    }
    if let Some(last) = lines.last_mut() {
        push_piece(piece, style_of_span(span), last);
    }
    piece.clear();
}

fn wrap_spans(ui: &mut Ui, spans: &[FlatSpan]) -> Vec<Vec<FlatSpan>> {
    let mut lines: Vec<Vec<FlatSpan>> = vec![Vec::new()];
    let mut width = 0.0f32;
    let mut at_line_start = true;
    for span in spans {
        let weight = weight_of(span.bold);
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
            if *width + *word_width > WRAP_WIDTH && !*at_line_start {
                push_wrapped(piece, span, lines);
                lines.push(Vec::new());
                *width = 0.0;
                *at_line_start = true;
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
            let advance = ui.text_width(c.to_string().as_str(), TEXT_SIZE, weight);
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
            if word_width > WRAP_WIDTH {
                for wc in word.drain(..) {
                    let advance = ui.text_width(wc.to_string().as_str(), TEXT_SIZE, weight);
                    if width + advance > WRAP_WIDTH && !at_line_start {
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
                    text: "Hello ".into(),
                    color: WHITE,
                    bold: false
                },
                FlatSpan {
                    text: "world".into(),
                    color: 0xff5555,
                    bold: false
                },
                FlatSpan {
                    text: "!".into(),
                    color: 0x12ab34,
                    bold: true
                },
            ]
        );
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
                    text: "Steve".into(),
                    color: 0x55ff55,
                    bold: false
                },
                FlatSpan {
                    text: " joined the game".into(),
                    color: 0xffff55,
                    bold: false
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
                    text: "Warn".into(),
                    color: 0xff5555,
                    bold: false
                },
                FlatSpan {
                    text: "!".into(),
                    color: 0xff5555,
                    bold: true
                },
                FlatSpan {
                    text: " ok".into(),
                    color: WHITE,
                    bold: false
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

    #[test]
    fn unknown_translation_keys_print_the_key_and_arguments() {
        let component = compound(vec![
            ("translate", text("some.missing.key")),
            ("with", Nbt::List(vec![text("one"), text("two")])),
        ]);
        assert_eq!(
            spans_plain(&flatten(&component, &lang())),
            "some.missing.key one two"
        );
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
        let mut bare = open_overlay();
        type_text(&mut bare, "/");
        assert_eq!(press(&mut bare, KeyCode::Enter).send, None);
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
        let outcome = press(&mut overlay, KeyCode::Tab);
        assert_eq!(
            outcome.send,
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
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/help");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/hero");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/help");
        overlay.key(KeyCode::Tab, None, false, true, false);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/hero");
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
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/help");
        press(&mut overlay, KeyCode::Backspace);
        let outcome = press(&mut overlay, KeyCode::Tab);
        assert_eq!(
            outcome.send,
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
            assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/he");
        }
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/he");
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
        overlay.draw(ui, now);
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
        assert!(lines[1].pieces.iter().any(|piece| piece.color == GRAY));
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
        let now = Instant::now();
        overlay.player_chat(&signed_chat("x", 3), now);
        overlay.delete(&delete_packet(3));
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["Removed.".to_string()]);
    }
}
