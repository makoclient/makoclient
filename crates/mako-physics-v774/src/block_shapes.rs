//! What a player bumps into for blocks that are neither a full cube nor one of the shapes
//! `collision` builds itself. Most collide with their outline; the rest are listed here by hand
//! and checked against the real client (`1.21.11-shapes`).

use crate::collision::BlockKind;
use crate::outline::{self, Outline};

/// Boxes in pixels: `[min x, min y, min z, max x, max y, max z]`.
pub type PixelBoxes = &'static [[i8; 6]];

const FULL_CUBE: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

const CACTUS: PixelBoxes = &[[1, 0, 1, 15, 15, 15]];
const LECTERN: PixelBoxes = &[[0, 0, 0, 16, 2, 16], [4, 2, 4, 12, 14, 12]];
const SHRIEKER: PixelBoxes = &[[0, 0, 0, 16, 8, 16]];
const MOSS_CARPET: PixelBoxes = &[[0, 0, 0, 16, 1, 16]];
const LEAF_LEVEL: PixelBoxes = &[[0, 11, 0, 16, 15, 16]];
const LEAF_SAGGING: PixelBoxes = &[[0, 11, 0, 16, 13, 16]];
// Both reach into the farmland below, which is a pixel lower than a full block.
const PITCHER_BULB: PixelBoxes = &[[5, -1, 5, 11, 3, 11]];
const PITCHER_CROP: PixelBoxes = &[[3, -1, 3, 13, 5, 13]];
const SIGN_BAR_ALONG_X: PixelBoxes = &[[0, 14, 6, 16, 16, 10]];
const SIGN_BAR_ALONG_Z: PixelBoxes = &[[6, 14, 0, 10, 16, 16]];

/// The kind of a block called `short_name` whose properties `property` answers; `None` when
/// `collision` decides. `cutout` tells plant-like blocks, which let water and rain through.
pub fn kind_of<'a>(
    short_name: &str,
    cutout: bool,
    property: impl Fn(&str) -> Option<&'a str>,
) -> Option<BlockKind> {
    let hand_made = match short_name {
        "cactus" => Some(CACTUS),
        "lectern" => Some(LECTERN),
        "sculk_shrieker" => Some(SHRIEKER),
        "pale_moss_carpet" if property("bottom") == Some("false") => {
            return Some(BlockKind::Passable);
        }
        "pale_moss_carpet" => Some(MOSS_CARPET),
        "big_dripleaf" => match property("tilt") {
            Some("full") => return Some(BlockKind::Passable),
            Some("partial") => Some(LEAF_SAGGING),
            _ => Some(LEAF_LEVEL),
        },
        "pitcher_crop" if property("half") == Some("upper") => return Some(BlockKind::Passable),
        "pitcher_crop" if property("age") == Some("0") => Some(PITCHER_BULB),
        "pitcher_crop" => Some(PITCHER_CROP),
        "bamboo" => return Some(BlockKind::Bamboo),
        "pointed_dripstone" => {
            return outline::find(short_name, property).map(BlockKind::Dripstone);
        }
        "scaffolding" => {
            return Some(BlockKind::Scaffolding {
                floor: property("bottom") == Some("true"),
            });
        }
        _ if short_name.ends_with("_wall_hanging_sign") => Some(match property("facing") {
            Some("east" | "west") => SIGN_BAR_ALONG_Z,
            _ => SIGN_BAR_ALONG_X,
        }),
        _ => None,
    };
    if let Some(boxes) = hand_made {
        return Some(BlockKind::Boxes {
            boxes,
            blocks_motion: !matches!(
                short_name,
                "pale_moss_carpet" | "big_dripleaf" | "pitcher_crop"
            ),
        });
    }
    if short_name.ends_with("_fence_gate") {
        return if property("open") == Some("true") {
            Some(BlockKind::Open)
        } else {
            outline::find(short_name, property).map(BlockKind::Tall)
        };
    }
    if short_name.ends_with("_wall") {
        return outline::find(short_name, property).map(BlockKind::Tall);
    }
    if is_open(short_name) {
        return Some(BlockKind::Open);
    }
    if is_passable(short_name) {
        return Some(BlockKind::Passable);
    }
    if !collides_with_outline(short_name) {
        return None;
    }
    // A filled composter still has the empty one's hollow.
    let shape = outline::find(short_name, |key| match (short_name, key) {
        ("composter", "level") => Some("0"),
        _ => property(key),
    })?;
    Some(outlined(shape, !cutout))
}

fn outlined(shape: Outline, blocks_motion: bool) -> BlockKind {
    if outline::boxes(shape) == [FULL_CUBE] {
        BlockKind::Solid
    } else {
        BlockKind::Outlined {
            shape,
            blocks_motion,
        }
    }
}

/// No collision, but water and rain stop at it.
fn is_open(short_name: &str) -> bool {
    ["_sign", "_banner", "_pressure_plate"]
        .iter()
        .any(|suffix| short_name.ends_with(suffix))
}

fn is_passable(short_name: &str) -> bool {
    matches!(
        short_name,
        "nether_portal"
            | "end_portal"
            | "end_gateway"
            | "structure_void"
            | "lever"
            | "tripwire_hook"
            | "melon_stem"
            | "pumpkin_stem"
            | "attached_melon_stem"
            | "attached_pumpkin_stem"
            | "big_dripleaf_stem"
            | "bush"
            | "closed_eyeblossom"
            | "open_eyeblossom"
            | "crimson_fungus"
            | "warped_fungus"
            | "torchflower"
            | "torchflower_crop"
            | "frogspawn"
            | "leaf_litter"
            | "pink_petals"
            | "wildflowers"
            | "pale_hanging_moss"
    ) || ["_button", "_coral_wall_fan"]
        .iter()
        .any(|suffix| short_name.ends_with(suffix))
}

fn collides_with_outline(short_name: &str) -> bool {
    matches!(
        short_name,
        "azalea"
            | "flowering_azalea"
            | "amethyst_cluster"
            | "bell"
            | "brewing_stand"
            | "cake"
            | "campfire"
            | "candle"
            | "cauldron"
            | "chest"
            | "chorus_flower"
            | "chorus_plant"
            | "cocoa"
            | "comparator"
            | "composter"
            | "conduit"
            | "daylight_detector"
            | "decorated_pot"
            | "dirt_path"
            | "dragon_egg"
            | "dried_ghast"
            | "enchanting_table"
            | "end_portal_frame"
            | "flower_pot"
            | "grindstone"
            | "heavy_core"
            | "hopper"
            | "lantern"
            | "lily_pad"
            | "mangrove_roots"
            | "muddy_mangrove_roots"
            | "piston"
            | "repeater"
            | "sculk_sensor"
            | "sea_pickle"
            | "sniffer_egg"
            | "sticky_piston"
            | "stonecutter"
            | "turtle_egg"
    ) || short_name.starts_with("potted_")
        || [
            "anvil",
            "glass_pane",
            "_amethyst_bud",
            "_bars",
            "_campfire",
            "_candle",
            "_carpet",
            "_cauldron",
            "_chain",
            "_chest",
            "_door",
            "_golem_statue",
            "_head",
            "_lantern",
            "_rod",
            "_sculk_sensor",
            "_shelf",
            "_skull",
            "_trapdoor",
            "candle_cake",
        ]
        .iter()
        .any(|suffix| short_name.ends_with(suffix))
}

#[cfg(test)]
mod tests;
