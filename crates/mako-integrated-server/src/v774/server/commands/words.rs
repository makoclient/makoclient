//! Reads what was typed from left to right, and says where it is wrong.

use mako_protocol::v774::nbt::Nbt;

use crate::v774::commands::{text, tr};

pub(super) const TICKS_PER_DAY: i64 = 24_000;
/// How much of a wrong command is shown before the place where it is wrong.
const SHOWN_BEFORE: usize = 10;

/// Why a command cannot run, and where in it the reason stands (when it was not understood).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::v774::server) struct Refusal {
    pub(super) reason: Nbt,
    pub(super) at: Option<usize>,
}

fn styled(color: &str, mut parts: Vec<(String, Nbt)>) -> Nbt {
    parts.push(("color".into(), Nbt::String(color.into())));
    Nbt::Compound(parts)
}

/// The lines a refused command answers with: the reason, and the place in what was typed.
pub(super) fn refusal_lines(typed: &str, refusal: &Refusal) -> Vec<Nbt> {
    let red = |inner: Nbt| {
        styled(
            "red",
            vec![
                ("text".into(), Nbt::String(String::new())),
                ("extra".into(), Nbt::List(vec![inner])),
            ],
        )
    };
    let mut lines = vec![red(refusal.reason.clone())];
    let Some(at) = refusal.at.filter(|at| typed.is_char_boundary(*at)) else {
        return lines;
    };
    let before = &typed[..at];
    let skipped = before.chars().count().saturating_sub(SHOWN_BEFORE);
    let shown: String = before.chars().skip(skipped).collect();
    let mut parts = Vec::new();
    if skipped > 0 {
        parts.push(text("..."));
    }
    if !shown.is_empty() {
        parts.push(text(&shown));
    }
    if at < typed.len() {
        parts.push(styled(
            "red",
            vec![
                ("text".into(), Nbt::String(typed[at..].into())),
                ("underlined".into(), Nbt::Byte(1)),
            ],
        ));
    }
    parts.push(styled(
        "red",
        vec![
            (
                "translate".into(),
                Nbt::String("command.context.here".into()),
            ),
            ("italic".into(), Nbt::Byte(1)),
        ],
    ));
    let suggest = Nbt::Compound(vec![
        ("action".into(), Nbt::String("suggest_command".into())),
        ("command".into(), Nbt::String(format!("/{typed}"))),
    ]);
    lines.push(red(styled(
        "gray",
        vec![
            ("text".into(), Nbt::String(String::new())),
            ("extra".into(), Nbt::List(parts)),
            ("click_event".into(), suggest),
        ],
    )));
    lines
}

pub(super) fn full(name: &str) -> String {
    if name.contains(':') {
        name.to_string()
    } else {
        format!("minecraft:{name}")
    }
}

pub(super) fn wrong(key: &str, with: Vec<Nbt>, at: usize) -> Refusal {
    Refusal {
        reason: tr(key, with),
        at: Some(at),
    }
}

pub(super) fn unknown_word<T>(at: usize) -> Parsed<T> {
    Err(wrong("command.unknown.argument", Vec::new(), at))
}

/// The words of a command, one space between them.
pub(super) struct Words<'a> {
    pub(super) text: &'a str,
    /// Only who may use commands may write `@a` and the like.
    pub(super) selectors: bool,
    pub(super) at: usize,
    /// Where the word before ended.
    pub(super) end: usize,
}

pub(super) type Parsed<T> = Result<T, Refusal>;

impl<'a> Words<'a> {
    pub(super) fn new(text: &'a str, selectors: bool) -> Self {
        Self {
            text,
            selectors,
            at: 0,
            end: 0,
        }
    }

    pub(super) fn peek(&self) -> Option<&'a str> {
        let rest = self.text.get(self.at..).filter(|rest| !rest.is_empty())?;
        // The options of a selector may hold spaces.
        let mut depth = 0;
        let end = rest.find(|c: char| {
            match c {
                '[' | '{' => depth += 1,
                ']' | '}' => depth -= 1,
                _ => {}
            }
            c == ' ' && depth <= 0
        });
        Some(&rest[..end.unwrap_or(rest.len())])
    }

    pub(super) fn take(&mut self) -> Option<(usize, &'a str)> {
        let word = self.peek()?;
        let start = self.at;
        self.end = start + word.len();
        self.at = (self.end + 1).min(self.text.len());
        Some((start, word))
    }

    /// The next word; a command that ends too early is refused at its end.
    pub(super) fn need(&mut self) -> Parsed<(usize, &'a str)> {
        self.take()
            .ok_or_else(|| wrong("command.unknown.command", Vec::new(), self.end))
    }

    pub(super) fn rest(&mut self) -> Parsed<&'a str> {
        let rest = self.text.get(self.at..).filter(|rest| !rest.is_empty());
        self.at = self.text.len();
        rest.ok_or_else(|| wrong("command.unknown.command", Vec::new(), self.end))
    }

    pub(super) fn finish(&mut self) -> Parsed<()> {
        let at = self.at;
        self.take().map_or(Ok(()), |_| {
            Err(wrong("command.unknown.argument", Vec::new(), at))
        })
    }

    pub(super) fn whole(&mut self, low: i32) -> Parsed<i32> {
        let (at, word) = self.need()?;
        let digits = word.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.');
        if !digits {
            return Err(wrong("parsing.int.expected", Vec::new(), at));
        }
        let value: i32 = word
            .parse()
            .map_err(|_| wrong("parsing.int.invalid", vec![Nbt::String(word.into())], at))?;
        if value < low {
            let with = vec![Nbt::Int(low), Nbt::Int(value)];
            return Err(wrong("argument.integer.low", with, at));
        }
        Ok(value)
    }

    pub(super) fn ticks(&mut self, low: i64) -> Parsed<i64> {
        let (at, word) = self.need()?;
        let split = word
            .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
            .unwrap_or(word.len());
        let (number, unit) = word.split_at(split);
        if number.is_empty() {
            return Err(wrong("parsing.float.expected", Vec::new(), at));
        }
        let number: f32 = number.parse().map_err(|_| {
            wrong(
                "parsing.float.invalid",
                vec![Nbt::String(number.into())],
                at,
            )
        })?;
        let factor = match unit {
            "" | "t" => 1.0,
            "s" => 20.0,
            "d" => TICKS_PER_DAY as f32,
            _ => {
                return Err(wrong("argument.time.invalid_unit", Vec::new(), self.end));
            }
        };
        // A whole number of 32 bits at most (`time set 99999999999` is 2147483647).
        let ticks = i64::from((number * factor).round() as i32);
        if ticks < low {
            let with = vec![Nbt::Int(low as i32), Nbt::Int(ticks as i32)];
            return Err(wrong("argument.time.tick_count_too_low", with, self.end));
        }
        Ok(ticks)
    }
}
