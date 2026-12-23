//! The tint colours one section's 1.8.9 vertices point to.

use crate::vertex::{TERRAIN_TINT_SLOTS, TINT_SLOTS};

pub const WHITE_TINT: u32 = 0xFF_FFFF;
/// Terrain leaves the rest of the slots that models can reach to them until its own run out.
const TERRAIN_SHARE: usize = TINT_SLOTS / 2;
const LOOKUP_BITS: u32 = 10;
const LOOKUP_SIZE: usize = 1 << LOOKUP_BITS;

/// Model vertices have room for fewer slots than all others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TintUser {
    Terrain,
    Model,
}

pub struct TintPalette {
    colors: Box<[u32; TERRAIN_TINT_SLOTS]>,
    /// Slot + 1 by colour, 0 where nothing is stored.
    lookup: Box<[u16; LOOKUP_SIZE]>,
    /// End of the used slots that models can reach and of those after them.
    low: usize,
    high: usize,
}

fn lookup_start(color: u32) -> usize {
    (color.wrapping_mul(0x9E37_79B1) >> (32 - LOOKUP_BITS)) as usize
}

fn rgb_distance(a: u32, b: u32) -> u32 {
    (0..3)
        .map(|i| {
            let d = ((a >> (i * 8)) & 255) as i32 - ((b >> (i * 8)) & 255) as i32;
            (d * d) as u32
        })
        .sum()
}

impl TintPalette {
    pub fn new() -> Self {
        let mut palette = Self {
            colors: Box::new([WHITE_TINT; TERRAIN_TINT_SLOTS]),
            lookup: Box::new([0; LOOKUP_SIZE]),
            low: 1,
            high: TINT_SLOTS,
        };
        palette.clear();
        palette
    }

    pub fn clear(&mut self) {
        self.colors.fill(WHITE_TINT);
        self.lookup.fill(0);
        self.lookup[lookup_start(WHITE_TINT)] = 1;
        (self.low, self.high) = (1, TINT_SLOTS);
    }

    /// The slot of a colour, or of the nearest one when no slot is left.
    pub fn intern(&mut self, color: u32, user: TintUser) -> u32 {
        let mut probe = lookup_start(color);
        while let Some(slot) = self.lookup[probe].checked_sub(1).map(usize::from) {
            if self.colors[slot] == color && (user == TintUser::Terrain || slot < TINT_SLOTS) {
                return slot as u32;
            }
            probe = (probe + 1) & (LOOKUP_SIZE - 1);
        }
        let Some(slot) = self.free_slot(user) else {
            return self.nearest(color, user) as u32;
        };
        self.colors[slot] = color;
        self.lookup[probe] = slot as u16 + 1;
        slot as u32
    }

    fn free_slot(&mut self, user: TintUser) -> Option<usize> {
        let high_free = user == TintUser::Terrain && self.high < TERRAIN_TINT_SLOTS;
        let end = if high_free && self.low >= TERRAIN_SHARE {
            &mut self.high
        } else if self.low < TINT_SLOTS {
            &mut self.low
        } else {
            return None;
        };
        *end += 1;
        Some(*end - 1)
    }

    fn nearest(&self, color: u32, user: TintUser) -> usize {
        let high = match user {
            TintUser::Terrain => TINT_SLOTS..self.high,
            TintUser::Model => 0..0,
        };
        (1..self.low)
            .chain(high)
            .min_by_key(|slot| rgb_distance(self.colors[*slot], color))
            .unwrap_or(0)
    }

    /// The colours up to the last used slot.
    pub fn used(&self) -> Vec<u32> {
        let end = if self.high > TINT_SLOTS {
            self.high
        } else {
            self.low
        };
        self.colors[..end].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_leaves_slots_for_models_and_fills_every_slot() {
        let mut palette = TintPalette::new();
        let color = |i: usize| i as u32 * 0x100;
        let mut slots: Vec<u32> = (1..TERRAIN_SHARE + 100)
            .map(|i| palette.intern(color(i), TintUser::Terrain))
            .collect();
        assert_eq!(
            palette.intern(0xAB_0000, TintUser::Model),
            TERRAIN_SHARE as u32
        );
        slots.extend(
            (TERRAIN_SHARE + 100..TERRAIN_TINT_SLOTS - 1)
                .map(|i| palette.intern(color(i), TintUser::Terrain)),
        );
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), TERRAIN_TINT_SLOTS - 2);
        assert_eq!(palette.used().len(), TERRAIN_TINT_SLOTS);
    }

    #[test]
    fn models_never_get_a_slot_out_of_their_reach() {
        let mut palette = TintPalette::new();
        for i in 1..300 {
            palette.intern(i, TintUser::Terrain);
        }
        assert!(palette.intern(290, TintUser::Terrain) >= TINT_SLOTS as u32);
        for i in 200..300 {
            assert!(palette.intern(i, TintUser::Model) < TINT_SLOTS as u32);
        }
    }

    #[test]
    fn a_full_palette_falls_back_to_the_nearest_colour() {
        let mut palette = TintPalette::new();
        for i in 1..TERRAIN_TINT_SLOTS as u32 {
            palette.intern(i * 0x4000, TintUser::Terrain);
        }
        let near = palette.intern(3 * 0x4000 + 1, TintUser::Terrain);
        assert_eq!(near, palette.intern(3 * 0x4000, TintUser::Terrain));
        assert_eq!(palette.intern(WHITE_TINT, TintUser::Terrain), 0);
    }
}
