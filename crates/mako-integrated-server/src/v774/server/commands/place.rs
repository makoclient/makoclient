//! A place in the world, as three coordinates.

use mako_protocol::v774::nbt::Nbt;

use super::super::State;
use super::Source;
use super::words::{Parsed, Words, wrong};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Coordinate {
    value: f64,
    relative: bool,
}

impl Coordinate {
    pub(super) fn from(self, here: f64) -> f64 {
        if self.relative {
            here + self.value
        } else {
            self.value
        }
    }
}

pub(super) type Place = [Coordinate; 3];

impl Words<'_> {
    pub(super) fn coordinate(&mut self, block: bool) -> Parsed<Coordinate> {
        let missing = if block {
            "argument.pos.missing.int"
        } else {
            "argument.pos.missing.double"
        };
        let (at, word) = self.need()?;
        let relative = word.starts_with('~');
        let number = word.strip_prefix('~').unwrap_or(word);
        if relative && number.is_empty() {
            return Ok(Coordinate {
                value: 0.0,
                relative,
            });
        }
        if !number.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.') {
            return Err(wrong(missing, Vec::new(), at));
        }
        let kind = if block && !relative { "int" } else { "double" };
        let invalid = || {
            let with = vec![Nbt::String(number.into())];
            wrong(&format!("parsing.{kind}.invalid"), with, at)
        };
        if kind == "int" && number.contains('.') {
            return Err(invalid());
        }
        let value: f64 = number.parse().map_err(|_| invalid())?;
        if !value.is_finite() || value.abs() > 30_000_000.0 {
            return Err(wrong("argument.pos.outofbounds", Vec::new(), at));
        }
        Ok(Coordinate { value, relative })
    }

    /// Three coordinates. A whole number across means the middle of the block, unless `block`.
    pub(super) fn place(&mut self, block: bool) -> Parsed<Place> {
        let mut place = [Coordinate {
            value: 0.0,
            relative: true,
        }; 3];
        for (axis, slot) in place.iter_mut().enumerate() {
            if axis > 0 && self.peek().is_none() {
                return Err(wrong("argument.pos3d.incomplete", Vec::new(), 0));
            }
            let whole = self.peek().is_some_and(|word| !word.contains('.'));
            *slot = self.coordinate(block)?;
            if !block && axis != 1 && whole && !slot.relative {
                slot.value += 0.5;
            }
        }
        Ok(place)
    }
}

impl State {
    pub(super) fn resolve(&self, source: &Source, place: Place) -> [f64; 3] {
        let here = source.here(self);
        std::array::from_fn(|axis| place[axis].from(here[axis]))
    }
}
