//! Counts differences per kind and block state, with the worst example of each.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use mako_world::BlockState;

use crate::quad::Quad;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Missing,
    Extra,
    Position,
    Texture,
    TextureCoordinate,
    Color,
    Light,
    Layer,
    Diagonal,
}

#[derive(Default)]
struct Entry {
    count: usize,
    worst: f32,
    example: String,
    /// The blocks that missing and extra faces look at.
    faced: BTreeMap<u16, usize>,
}

#[derive(Default)]
pub struct Report {
    entries: HashMap<(Kind, u16), Entry>,
    /// Wrong quads and all quads per scene and settings.
    scenes: BTreeMap<String, (usize, usize)>,
}

impl Report {
    pub fn add(
        &mut self,
        kind: Kind,
        state: BlockState,
        error: f32,
        example: impl FnOnce() -> String,
    ) {
        let entry = self.entries.entry((kind, state.0)).or_default();
        entry.count += 1;
        if entry.count == 1 || error > entry.worst {
            entry.worst = error;
            entry.example = example();
        }
    }

    pub fn add_faced(&mut self, kind: Kind, state: BlockState, faced: BlockState) {
        let entry = self.entries.entry((kind, state.0)).or_default();
        *entry.faced.entry(faced.id()).or_default() += 1;
    }

    pub fn add_scene(&mut self, name: String, wrong: usize, quads: usize) {
        let scene = self.scenes.entry(name).or_default();
        scene.0 += wrong;
        scene.1 += quads;
    }

    pub fn merge(mut self, other: Self) -> Self {
        for (key, theirs) in other.entries {
            let entry = self.entries.entry(key).or_default();
            if entry.count == 0 || theirs.worst > entry.worst {
                entry.worst = theirs.worst;
                entry.example = theirs.example;
            }
            entry.count += theirs.count;
            for (id, count) in theirs.faced {
                *entry.faced.entry(id).or_default() += count;
            }
        }
        for (name, (wrong, quads)) in other.scenes {
            self.add_scene(name, wrong, quads);
        }
        self
    }

    pub fn wrong_quads(&self) -> usize {
        self.scenes.values().map(|(wrong, _)| wrong).sum()
    }

    pub fn quads(&self) -> usize {
        self.scenes.values().map(|(_, quads)| quads).sum()
    }

    pub fn summary(&self) -> String {
        let mut totals: BTreeMap<Kind, (usize, usize)> = BTreeMap::new();
        for ((kind, _), entry) in &self.entries {
            let total = totals.entry(*kind).or_default();
            total.0 += entry.count;
            total.1 += 1;
        }
        let mut out = format!("{} of {} quads differ\n", self.wrong_quads(), self.quads());
        for (kind, (count, states)) in totals {
            let _ = writeln!(out, "  {kind:?}: {count} quads in {states} block states");
        }
        out
    }

    pub fn text(&self) -> String {
        let mut out = self.summary();
        let _ = writeln!(out, "\nscene: wrong quads / quads");
        for (name, (wrong, quads)) in &self.scenes {
            let _ = writeln!(out, "  {name}: {wrong} / {quads}");
        }
        let mut list: Vec<_> = self.entries.iter().collect();
        list.sort_by_key(|((kind, state), e)| (*kind, std::cmp::Reverse(e.count), *state));
        for ((kind, state), e) in list {
            let state = BlockState(*state);
            let _ = writeln!(
                out,
                "\n{kind:?} {}:{} x{} worst {:.4}\n  {}",
                state.id(),
                state.meta(),
                e.count,
                e.worst,
                e.example
            );
            if !e.faced.is_empty() {
                let mut faced: Vec<_> = e.faced.iter().map(|(id, n)| (n, id)).collect();
                faced.sort_unstable_by(|a, b| b.cmp(a));
                faced.truncate(8);
                let _ = writeln!(out, "  faces (count, block): {faced:?}");
            }
        }
        out
    }
}

/// Positions in 1/16 block from the section corner.
pub fn describe(quad: &Quad) -> String {
    let mut out = format!("{} {:?}", quad.sprite, quad.layer);
    for v in &quad.vertices {
        let [x, y, z] = v.pos.map(|p| p * 16.0);
        let [r, g, b] = v.color;
        let _ = write!(
            out,
            "\n      at {x:.3} {y:.3} {z:.3} uv {:.3} {:.3} rgb {r:.0} {g:.0} {b:.0} sky {} block {}",
            v.uv[0], v.uv[1], v.sky, v.block
        );
    }
    out
}
