//! Who has which cells of the entity sheet. The areas follow each other in the order below, so two
//! of them can't share a cell; a new user of the sheet gets a line here.

use std::sync::LazyLock;

use mako_render::v774::{CELL_SIZE, COSMETIC_CELLS, SHEET_SIZE, SHEET_SLOTS};

use super::entities::{self, armour, hanging, item_cells, shot_objects, trims};
use super::{banners, block_things, lids, maps, sheet_pool};

/// Cells in a row of the sheet.
pub const COLUMNS: u16 = (SHEET_SIZE / CELL_SIZE) as u16;

macro_rules! areas {
    ($($(#[$doc:meta])* $area:ident: $cells:expr, $align:expr;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Area {
            $($(#[$doc])* $area,)*
        }

        /// The first cell of every area and the one after the last.
        static STARTS: LazyLock<Vec<u16>> = LazyLock::new(|| {
            // The textures of the mobs, the villagers' clothes and the default skins come first.
            let mut next: u16 = entities::fixed_cells();
            let mut starts = Vec::new();
            $(
                next = next.next_multiple_of($align);
                starts.push(next);
                next += $cells as u16;
            )*
            starts.push(next);
            debug_assert!(next <= SHEET_SLOTS, "{next} cells are more than the sheet has");
            starts
        });
    };
}

areas! {
    Skins: entities::SKIN_RING_SLOTS, 1;
    MainHand: 1, 1;
    Items: item_cells::ITEM_CELLS, 1;
    Armour: armour::ARMOUR_CELLS, 1;
    Projectiles: entities::PROJECTILE_CELLS, 1;
    Glint: 1, 1;
    Shadow: 1, 1;
    Fire: 2, 1;
    Hanging: hanging::CELLS, 1;
    Banners: banners::RING_SLOTS, 1;
    OffHand: 1, 1;
    /// Whole rows, for textures of all sizes.
    Pool: sheet_pool::POOL_CELLS, COLUMNS;
    Maps: maps::CELLS, 1;
    Lids: lids::CELLS, 1;
    BlockThings: block_things::CELLS, 1;
    Trims: trims::TRIM_SLOTS, 1;
    Crystal: 1, 1;
    Beam: 1, 1;
    ShotObjects: shot_objects::CELLS, 1;
    Hats: COSMETIC_CELLS, 1;
    /// Two rows with the dragon in the last two columns and more skins in the others.
    DragonAndSkins: 2 * COLUMNS, COLUMNS;
}

impl Area {
    pub fn start(self) -> u16 {
        STARTS[self as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_areas_fit_on_the_sheet() {
        let end = STARTS[STARTS.len() - 1];
        assert!(end <= SHEET_SLOTS, "{end} of {SHEET_SLOTS} cells");
        assert!(STARTS.is_sorted());
    }
}
