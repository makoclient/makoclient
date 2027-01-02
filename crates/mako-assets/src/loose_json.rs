//! JSON as people write it in their resource packs. The real 1.8.9 client reads far more than the standard allows:
//! line breaks inside a string, comments, single quotes, names without quotes. What it takes was recorded
//! (`tools/pack-probe-cases.py`, `tests/fixtures/pack-probe-*.json`).

use serde::de::DeserializeOwned;
use serde_json::{Map, Number, Value};

/// Deeper than any real file, and shallow enough for the stack.
const MAX_DEPTH: u32 = 128;

/// Reads the value at the start of a pack's file. What follows it is left out, as 1.21.11 does.
pub(crate) fn read<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    let strict = match serde_json::from_slice(bytes) {
        Ok(read) => return Ok(read),
        Err(error) => error,
    };
    match Reader::new(&String::from_utf8_lossy(bytes)).document() {
        Some(value) => serde_json::from_value(value),
        None => Err(strict),
    }
}

/// A number as the real 1.8.9 client reads it: what is behind the point does not count.
pub(crate) fn whole(value: &Value) -> Option<u32> {
    let whole = value.as_f64()?.trunc();
    (0.0..=f64::from(u32::MAX))
        .contains(&whole)
        .then_some(whole as u32)
}

/// A switch, which may stand in quotes.
pub(crate) fn switch(value: &Value) -> Option<bool> {
    match value {
        Value::String(text) => Some(text.eq_ignore_ascii_case("true")),
        other => other.as_bool(),
    }
}

struct Reader<'a> {
    rest: &'a str,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            rest: text.strip_prefix('\u{feff}').unwrap_or(text),
        }
    }

    fn document(mut self) -> Option<Value> {
        self.blanks()?;
        // Put in front of JSON on web pages, so that no script can run it.
        self.take(")]}'\n");
        self.value(0)
    }

    fn take(&mut self, token: &str) -> bool {
        let rest = self.rest.strip_prefix(token);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    /// Steps over blanks and comments. `None` for a comment without an end.
    fn blanks(&mut self) -> Option<()> {
        loop {
            self.rest = self.rest.trim_start_matches([' ', '\t', '\r', '\n']);
            if self.take("/*") {
                self.rest = self.rest.split_once("*/")?.1;
            } else if self.rest.starts_with('#') || self.rest.starts_with("//") {
                let end = self.rest.find(['\r', '\n']).unwrap_or(self.rest.len());
                self.rest = &self.rest[end..];
            } else {
                return Some(());
            }
        }
    }

    fn value(&mut self, depth: u32) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.blanks()?;
        if self.take("{") {
            self.object(depth)
        } else if self.take("[") {
            self.array(depth)
        } else if let Some(text) = self.quoted() {
            Some(Value::String(text?))
        } else {
            self.word().map(bare)
        }
    }

    fn object(&mut self, depth: u32) -> Option<Value> {
        let mut fields = Map::new();
        self.blanks()?;
        if self.take("}") {
            return Some(Value::Object(fields));
        }
        loop {
            self.blanks()?;
            let name = match self.quoted() {
                Some(name) => name?,
                None => self.word()?.to_owned(),
            };
            self.blanks()?;
            if !self.take(":") {
                self.take("=").then_some(())?;
                self.take(">");
            }
            let value = self.value(depth + 1)?;
            fields.insert(name, value);
            self.blanks()?;
            if self.take("}") {
                return Some(Value::Object(fields));
            }
            (self.take(",") || self.take(";")).then_some(())?;
        }
    }

    /// A missing element counts as `null`.
    fn array(&mut self, depth: u32) -> Option<Value> {
        let mut list = Vec::new();
        self.blanks()?;
        if self.take("]") {
            return Some(Value::Array(list));
        }
        loop {
            self.blanks()?;
            if self.rest.starts_with([',', ';', ']']) {
                list.push(Value::Null);
            } else {
                list.push(self.value(depth + 1)?);
            }
            self.blanks()?;
            if self.take("]") {
                return Some(Value::Array(list));
            }
            (self.take(",") || self.take(";")).then_some(())?;
        }
    }

    /// The string at the reader, if there is one: `Some(None)` for a broken one.
    fn quoted(&mut self) -> Option<Option<String>> {
        let quote = self
            .rest
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''))?;
        self.rest = &self.rest[1..];
        Some(self.string(quote))
    }

    fn string(&mut self, quote: char) -> Option<String> {
        let mut units: Vec<u16> = Vec::new();
        let mut unit = [0; 2];
        loop {
            let end = self.rest.find([quote, '\\'])?;
            units.extend(self.rest[..end].encode_utf16());
            let escaped = self.rest[end..].starts_with('\\');
            self.rest = &self.rest[end + 1..];
            if !escaped {
                // Half a surrogate pair stands for itself in the game and has no place in a Rust string.
                return Some(String::from_utf16_lossy(&units));
            }
            let code = self.rest.chars().next()?;
            self.rest = &self.rest[code.len_utf8()..];
            let c = match code {
                'u' => {
                    let digits = self.rest.get(..4)?;
                    digits
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit())
                        .then_some(())?;
                    units.push(u16::from_str_radix(digits, 16).ok()?);
                    self.rest = &self.rest[4..];
                    continue;
                }
                't' => '\t',
                'b' => '\u{8}',
                'n' => '\n',
                'r' => '\r',
                'f' => '\u{c}',
                other => other,
            };
            units.extend_from_slice(c.encode_utf16(&mut unit));
        }
    }

    /// A name or a value without quotes.
    fn word(&mut self) -> Option<&'a str> {
        const ENDS: [char; 16] = [
            ' ', '\t', '\r', '\n', '\u{c}', '/', '\\', ';', '#', '=', '{', '}', '[', ']', ':', ',',
        ];
        let end = self.rest.find(ENDS).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        (!word.is_empty()).then_some(word)
    }
}

fn bare(word: &str) -> Value {
    for (name, value) in [
        ("null", Value::Null),
        ("true", Value::Bool(true)),
        ("false", Value::Bool(false)),
    ] {
        if word.eq_ignore_ascii_case(name) {
            return value;
        }
    }
    word.parse::<Number>()
        .map_or_else(|_| Value::String(word.to_owned()), Value::Number)
}

#[cfg(test)]
pub(crate) mod recorded {
    use std::io::{Cursor, Write};

    use serde_json::{Map, Value};

    use super::*;
    use crate::ResourcePack;

    pub(crate) const V189: &str =
        include_str!("../../mako-difftest/traces/1.8.9-packs-read/pack-probe.json");
    pub(crate) const V1211: &str =
        include_str!("../../mako-difftest/traces/1.21.11-packs-read/pack-probe.json");

    /// A file and what a real client read from it: `None` when it refused the file.
    pub(crate) struct Case {
        pub(crate) name: String,
        pub(crate) bytes: Vec<u8>,
        pub(crate) read: Option<Value>,
    }

    /// The whole recording. One string in it holds half a surrogate pair, which strict JSON has no place for.
    pub(crate) fn recording(text: &str) -> Value {
        read(text.as_bytes()).unwrap()
    }

    pub(crate) fn cases(text: &str, kind: &str) -> Vec<Case> {
        let recording = recording(text);
        let files = recording["files"].as_array().unwrap();
        let files = files.iter().find(|files| files["kind"] == kind).unwrap();
        let cases = files["cases"].as_array().unwrap().iter().map(|case| Case {
            name: case["name"].as_str().unwrap().to_owned(),
            // Each character stands for a byte.
            bytes: (case["bytes"].as_str().unwrap().chars())
                .map(|c| u8::try_from(c).unwrap())
                .collect(),
            read: Some(case["read"].clone()).filter(|read| read.get("error").is_none()),
        });
        cases.collect()
    }

    fn fields(bytes: &[u8]) -> Option<Map<String, Value>> {
        read(bytes).ok()
    }

    #[test]
    fn every_file_that_a_real_client_reads_is_read() {
        for (text, kinds) in [
            (V189, &["animation", "model", "blockstate"][..]),
            (V1211, &["animation", "model", "lang"][..]),
        ] {
            for kind in kinds {
                let cases = cases(text, kind);
                assert!(cases.len() > 50, "{kind}");
                for case in cases.iter().filter(|case| case.read.is_some()) {
                    assert!(fields(&case.bytes).is_some(), "{kind} {}", case.name);
                }
            }
        }
    }

    /// A language file shows every string and name as it was read.
    #[test]
    fn the_strings_are_those_of_the_real_client() {
        let mut compared = 0;
        for case in cases(V1211, "lang") {
            if let Some(real) = &case.read {
                assert_eq!(
                    fields(&case.bytes).as_ref(),
                    real.as_object(),
                    "{}",
                    case.name
                );
                compared += 1;
            }
        }
        assert!(compared > 25, "{compared}");
    }

    /// No real client reads these, whatever the kind of file.
    #[test]
    fn what_no_real_client_reads_stays_unread() {
        let real: Vec<Case> = [(V189, "animation"), (V1211, "animation"), (V1211, "lang")]
            .into_iter()
            .flat_map(|(text, kind)| cases(text, kind))
            .collect();
        let mut refused = 0;
        for case in cases(V1211, "lang") {
            let someone =
                (real.iter()).any(|other| other.name == case.name && other.read.is_some());
            assert_eq!(fields(&case.bytes).is_some(), someone, "{}", case.name);
            refused += usize::from(!someone);
        }
        assert!(refused > 15, "{refused}");
    }

    #[test]
    fn a_file_without_an_end_or_bottom_is_refused() {
        for text in [
            "[".repeat(100_000),
            "{a:".repeat(100_000),
            "{a: /* b".into(),
            "{a:/".into(),
        ] {
            assert!(read::<Value>(text.as_bytes()).is_err());
        }
        for text in [
            "",
            "'",
            "'\\",
            "'\\u00",
            "'\\u00\u{e9}",
            "{a",
            "{a=",
            "[1",
            "[1,",
            "{a:1;",
        ] {
            assert!(read::<Value>(text.as_bytes()).is_err(), "{text}");
        }
    }

    /// Every pack that the real 1.8.9 or 1.21.11 client lists is listed, with the same words below its name.
    #[test]
    fn packs_with_an_odd_description_file_are_listed_like_in_the_real_clients() {
        let (old, new) = (recording(V189), recording(V1211));
        let (mut listed, mut ours_alone) = (0, Vec::new());
        for case in cases(V189, "pack") {
            let name = format!("{}.zip", case.name);
            let real = |list: &Value| {
                let pack = &list["packs"][&name];
                pack.get("description").is_some().then(|| pack.clone())
            };
            let (old, new) = (real(&old), real(&new));
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&case.bytes).unwrap();
            let pack = ResourcePack::from_zip(name, zip.finish().unwrap().into_inner());
            let Some(shown) = new.as_ref().or(old.as_ref()) else {
                if pack.is_ok() {
                    ours_alone.push(case.name);
                }
                continue;
            };
            listed += 1;
            let pack = pack.unwrap_or_else(|error| panic!("{}: {error}", case.name));
            // 1.8.9 ends each text with a reset.
            let words = shown["description"].as_str().unwrap();
            let words = words.strip_suffix("§r").unwrap_or(words);
            match case.name.as_str() {
                "description_decimal" => assert_eq!((words, &*pack.description), ("5.50", "5.5")),
                "description_translate" => {
                    assert_eq!((words, &*pack.description), ("Done", "gui.done"));
                }
                _ => assert_eq!(pack.description, words, "{}", case.name),
            }
            // Numbers that no format has.
            if let Some(old) =
                old.filter(|_| !["format_huge", "format_negative"].contains(&&*case.name))
            {
                assert_eq!(old["format"], pack.format, "{}", case.name);
            }
        }
        assert!(listed > 60, "{listed}");
        ours_alone.sort_unstable();
        // Listed without words or without a format.
        assert_eq!(
            ours_alone,
            [
                "description_list_empty",
                "description_null",
                "description_object_empty",
                "description_object_unknown",
                "format_bare_word",
                "format_hex",
                "format_leading_zero",
                "format_nan",
                "format_plus",
            ]
        );
    }
}
