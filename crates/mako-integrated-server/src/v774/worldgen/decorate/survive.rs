use super::blocks::{Blocks, State};
use super::level::{Level, Pos};

const SIDES: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

const ON_SOIL: [&str; 24] = [
    "short_grass",
    "tall_grass",
    "fern",
    "large_fern",
    "bush",
    "firefly_bush",
    "sweet_berry_bush",
    "dandelion",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "oxeye_daisy",
    "cornflower",
    "lily_of_the_valley",
    "torchflower",
    "sunflower",
    "lilac",
    "rose_bush",
    "peony",
    "pink_petals",
    "wildflowers",
    "open_eyeblossom",
    "closed_eyeblossom",
];

pub fn survives(level: &dyn Level, blocks: &Blocks, at: Pos, block: &str) -> bool {
    let short = block.trim_start_matches("minecraft:");
    let below = level.state(at.offset(0, -1, 0));
    let below_name = blocks.info(below).block.as_str();
    let tagged = |state: State, tag: &str| blocks.in_tag(state, tag);
    let soil = tagged(below, "minecraft:dirt") || below_name == "minecraft:farmland";
    match short {
        "dead_bush" | "short_dry_grass" | "tall_dry_grass" => {
            soil || tagged(below, "minecraft:sand") || tagged(below, "minecraft:terracotta")
        }
        "cactus" => {
            (below_name == "minecraft:cactus" || tagged(below, "minecraft:sand"))
                && SIDES.iter().all(|&(x, z)| {
                    let side = blocks.info(level.state(at.offset(x, 0, z)));
                    !side.solid && side.block != "minecraft:lava"
                })
                && !blocks.is_liquid(level.state(at.offset(0, 1, 0)))
        }
        "cactus_flower" => below_name == "minecraft:cactus" || blocks.is_solid(below),
        "sugar_cane" => {
            below_name == "minecraft:sugar_cane"
                || ((soil || tagged(below, "minecraft:sand"))
                    && SIDES.iter().any(|&(x, z)| {
                        let side = blocks.info(level.state(at.offset(x, -1, z)));
                        side.fluid.is_some() || side.block == "minecraft:frosted_ice"
                    }))
        }
        "leaf_litter" => blocks.is_solid(below),
        "brown_mushroom" | "red_mushroom" => tagged(below, "minecraft:mushroom_grow_block"),
        _ if ON_SOIL.contains(&short)
            || short.ends_with("_tulip")
            || short.ends_with("_sapling") =>
        {
            soil
        }
        _ => true,
    }
}
