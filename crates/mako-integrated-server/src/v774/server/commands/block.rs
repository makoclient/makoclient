//! A block as a command names it, with properties in brackets (`1.21.11-command-states`, run
//! 53166328107). It is read by position and not by words: spaces may stand in the brackets, and an
//! open one must not swallow what follows.

use mako_world_v774::BlockRegistry;

use super::words::{Parsed, Refusal, Words, full, wrong};
use crate::v774::commands::string;

/// A property that was left out has its default where the block is placed, and any value where it is
/// looked for.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct TypedBlock {
    pub(super) state: u32,
    /// The properties that were not left out.
    given: Vec<String>,
}

impl TypedBlock {
    pub(super) fn is_like(&self, blocks: &BlockRegistry, state: u32) -> bool {
        blocks.block_name(state) == blocks.block_name(self.state)
            && self
                .given
                .iter()
                .all(|key| blocks.property(state, key) == blocks.property(self.state, key))
    }
}

fn unclosed(at: usize) -> Refusal {
    wrong("argument.block.property.unclosed", Vec::new(), at)
}

impl<'a> Words<'a> {
    pub(super) fn block(&mut self, blocks: &BlockRegistry) -> Parsed<TypedBlock> {
        let at = self.at;
        if self.left().is_empty() {
            return Err(wrong("command.unknown.command", Vec::new(), self.end));
        }
        let name =
            full(self.run(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '.' | '/' | ':')));
        let Some(state) = blocks.default_state(&name) else {
            return Err(wrong("argument.block.id.invalid", vec![string(&name)], at));
        };
        let mut block = TypedBlock {
            state,
            given: Vec::new(),
        };
        if self.skip('[') {
            self.properties(&name, &mut block, blocks)?;
        }
        self.end = self.at;
        if !self.left().is_empty() && !self.skip(' ') {
            return Err(wrong("command.expected.separator", Vec::new(), self.at));
        }
        Ok(block)
    }

    /// Everything behind the opening bracket, with the closing one.
    fn properties(
        &mut self,
        name: &str,
        block: &mut TypedBlock,
        blocks: &BlockRegistry,
    ) -> Parsed<()> {
        self.spaces();
        // A comma may stand directly before the closing bracket.
        while !self.skip(']') {
            self.spaces();
            let at = self.at;
            if self.left().is_empty() {
                return Err(unclosed(at));
            }
            let key = self.maybe_quoted()?;
            let Some(default) = blocks.property(block.state, &key) else {
                let with = vec![string(name), string(&key)];
                return Err(wrong("argument.block.property.unknown", with, at));
            };
            if block.given.contains(&key) {
                let with = vec![string(&key), string(name)];
                return Err(wrong("argument.block.property.duplicate", with, at));
            }
            let end = self.at;
            self.spaces();
            if !self.skip('=') {
                let with = vec![string(&key), string(name)];
                return Err(wrong("argument.block.property.novalue", with, end));
            }
            self.spaces();
            let at = self.at;
            let value = self.maybe_quoted()?;
            let state = if default.parse::<u32>().is_ok() {
                // `08` and `+8` are 8.
                let number = value.parse::<u32>().ok();
                number.and_then(|n| blocks.with_property(block.state, &key, &n.to_string()))
            } else {
                blocks.with_property(block.state, &key, &value)
            };
            let Some(state) = state else {
                let with = vec![string(name), string(&value), string(&key)];
                return Err(wrong("argument.block.property.invalid", with, at));
            };
            block.state = state;
            block.given.push(key);
            self.spaces();
            if !self.skip(',') && !self.left().starts_with(']') {
                return Err(unclosed(self.at));
            }
        }
        Ok(())
    }

    /// A key or a value.
    fn maybe_quoted(&mut self) -> Parsed<String> {
        let quote = if self.skip('"') {
            '"'
        } else if self.skip('\'') {
            '\''
        } else {
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+');
            return Ok(self.run(plain).into());
        };
        let mut word = String::new();
        let mut chars = self.left().char_indices();
        while let Some((at, c)) = chars.next() {
            if c == quote {
                self.at += at + 1;
                return Ok(word);
            }
            if c != '\\' {
                word.push(c);
                continue;
            }
            match chars.next() {
                Some((_, c)) if c == quote => word.push(c),
                Some((at, c)) => {
                    let with = vec![string(&c.to_string())];
                    return Err(wrong("parsing.quote.escape", with, self.at + at));
                }
                None => break,
            }
        }
        let end = self.text.len();
        Err(wrong("parsing.quote.expected.end", Vec::new(), end))
    }

    fn left(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or("")
    }

    fn run(&mut self, wanted: impl Fn(char) -> bool) -> &'a str {
        let left = self.left();
        let end = left.find(|c| !wanted(c)).unwrap_or(left.len());
        self.at += end;
        &left[..end]
    }

    fn spaces(&mut self) {
        self.run(|c| c == ' ');
    }

    fn skip(&mut self, c: char) -> bool {
        let there = self.left().starts_with(c);
        if there {
            self.at += c.len_utf8();
        }
        there
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::super::words::refusal_lines;
    use super::*;

    const BLOCKS: &[u8] = br#"{
        "minecraft:stone": {"states": [{"id": 0, "default": true}]},
        "minecraft:oak_stairs": {"states": [
            {"id": 1, "properties": {"facing": "east", "half": "top"}},
            {"id": 2, "default": true, "properties": {"facing": "east", "half": "bottom"}},
            {"id": 3, "properties": {"facing": "west", "half": "top"}},
            {"id": 4, "properties": {"facing": "west", "half": "bottom"}}
        ]},
        "minecraft:water": {"states": [
            {"id": 5, "default": true, "properties": {"level": "0"}},
            {"id": 6, "properties": {"level": "8"}}
        ]}
    }"#;

    /// The state that `typed` means. A refusal has to be one that can be shown.
    fn read(blocks: &BlockRegistry, typed: &str) -> Option<u32> {
        let mut words = Words::new(typed, true);
        let block = words.block(blocks);
        match block.and_then(|block| words.finish().map(|()| block.state)) {
            Ok(state) => Some(state),
            Err(refusal) => {
                assert!(typed.is_char_boundary(refusal.at.unwrap()), "{typed}");
                assert_eq!(refusal_lines(typed, &refusal).len(), 2);
                None
            }
        }
    }

    #[test]
    fn a_block_broken_anywhere_gets_an_answer() {
        let blocks = BlockRegistry::from_blocks_report(BLOCKS).unwrap();
        for line in [
            r#"oak_stairs[ "facing" = 'we\'st' , half = top ]"#,
            "minecraft:oak_stairs[half=top,facing=west]",
            "water[level=+08,]",
        ] {
            for (at, _) in line.char_indices() {
                read(&blocks, &line[..at]);
                for odd in ["\u{e9}", "\u{1f600}", "[", "]", "{", "\"", "\\", " ", "\0"] {
                    read(&blocks, &format!("{}{odd}{}", &line[..at], &line[at..]));
                    read(&blocks, &format!("{}{odd}", &line[..at]));
                }
            }
        }
    }

    /// What the real game answers here is not recorded, only that nothing may be placed.
    #[test]
    fn a_block_that_is_not_understood_is_never_placed() {
        let blocks = BlockRegistry::from_blocks_report(BLOCKS).unwrap();
        for block in [
            "oak_stairs[facing half]",
            "oak_stairs[facing=east, ",
            r#"oak_stairs["facing\"#,
            r#"oak_stairs["facing\\"=west]"#,
            "water[level=-0]",
            "minecraft:stone:stone",
            ":stone",
            "stone{Items:[]}",
            "oak_stairs[facing=west]{Items:[]}",
            "#stairs",
        ] {
            assert_eq!(read(&blocks, block), None, "{block}");
        }
    }

    #[test]
    fn a_long_block_is_read_at_once() {
        const LONG: usize = 32_000;
        let blocks = BlockRegistry::from_blocks_report(BLOCKS).unwrap();
        let started = Instant::now();
        let single = "[]a\"'\\,=0 \u{e9}\u{1f600}".chars().map(String::from);
        let more = ["[{", "a ", "\\\"", "facing=west,"].map(String::from);
        for part in single.chain(more) {
            let long = part.repeat(LONG / part.len());
            for start in [
                "",
                "oak_stairs",
                "oak_stairs[",
                "oak_stairs[facing=",
                "oak_stairs[\"",
            ] {
                assert_eq!(
                    read(&blocks, &format!("{start}{long}")),
                    None,
                    "{start}{part}"
                );
            }
        }
        let spaces = " ".repeat(LONG);
        let padded = format!("oak_stairs[{spaces}facing{spaces}={spaces}west{spaces}]");
        assert_eq!(read(&blocks, &padded), Some(4));
        let eight = format!("water[level={}8]", "0".repeat(LONG));
        assert_eq!(read(&blocks, &eight), Some(6));
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}
