use mako_protocol::v774::configuration::{Registry, RegistryEntry, RegistryTags};
use mako_protocol::v774::nbt::Nbt;
use std::collections::HashMap;

use mako_world_v774::{AIR, BlockRegistry, Dimension, ItemRegistry};

use super::mobs::MobKind;

pub const OVERWORLD: &str = "minecraft:overworld";
pub const REGISTRY_DIMENSION_TYPE: &str = "minecraft:dimension_type";
pub const REGISTRY_BIOME: &str = "minecraft:worldgen/biome";
pub const REGISTRY_ENTITY_TYPE: &str = "minecraft:entity_type";
pub const PLAYER: &str = "minecraft:player";
pub const PLAYER_KIND: i32 = 0;
pub const ITEM: &str = "minecraft:item";
pub const ITEM_KIND: i32 = 1;
pub const FIRST_MOB_KIND: i32 = 2;

fn flag(value: bool) -> Nbt {
    Nbt::Byte(i8::from(value))
}

pub fn overworld_dimension_type(dimension: Dimension) -> Nbt {
    Nbt::Compound(vec![
        ("has_skylight".into(), flag(true)),
        ("has_ceiling".into(), flag(false)),
        ("coordinate_scale".into(), Nbt::Double(1.0)),
        ("ambient_light".into(), Nbt::Float(0.0)),
        ("min_y".into(), Nbt::Int(dimension.min_y)),
        ("height".into(), Nbt::Int(dimension.height as i32)),
        ("logical_height".into(), Nbt::Int(dimension.height as i32)),
        (
            "infiniburn".into(),
            Nbt::String("#minecraft:infiniburn_overworld".into()),
        ),
        ("effects".into(), Nbt::String("minecraft:overworld".into())),
        ("natural".into(), flag(true)),
        ("ultrawarm".into(), flag(false)),
        ("bed_works".into(), flag(true)),
        ("respawn_anchor_works".into(), flag(false)),
        ("piglin_safe".into(), flag(false)),
        ("has_raids".into(), flag(true)),
        ("monster_spawn_light_level".into(), Nbt::Int(7)),
        ("monster_spawn_block_light_limit".into(), Nbt::Int(0)),
    ])
}

pub fn registries(dimension: Dimension) -> Vec<Registry> {
    vec![
        Registry {
            id: REGISTRY_DIMENSION_TYPE.into(),
            entries: vec![RegistryEntry {
                id: OVERWORLD.into(),
                data: Some(overworld_dimension_type(dimension)),
            }],
        },
        Registry {
            id: REGISTRY_BIOME.into(),
            entries: vec![RegistryEntry {
                id: "minecraft:plains".into(),
                data: None,
            }],
        },
        Registry {
            id: REGISTRY_ENTITY_TYPE.into(),
            entries: [PLAYER, ITEM]
                .into_iter()
                .chain(MobKind::ALL.iter().map(|kind| kind.name()))
                .map(|id| RegistryEntry {
                    id: id.into(),
                    data: None,
                })
                .collect(),
        },
    ]
}

pub fn tags() -> Vec<RegistryTags> {
    Vec::new()
}

pub fn item_blocks(items: &ItemRegistry, blocks: &BlockRegistry) -> HashMap<i32, u32> {
    let mut map = HashMap::new();
    for index in 0..items.item_count() {
        let Ok(index) = u16::try_from(index) else {
            break;
        };
        let Some(name) = items.name(index) else {
            continue;
        };
        if let Some(state) = blocks.default_state(name)
            && state != AIR
        {
            map.insert(i32::from(index), state);
        }
    }
    map
}
