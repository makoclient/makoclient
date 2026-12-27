use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use mako_assets::MinecraftDir;
use mako_integrated_server::v774::{
    Distances, FlatBlocks, HostConfig, LocalServer, RecipeBook, SavesV774, ServerConfig, TcpHost,
    item_blocks,
};
use mako_protocol::v774::address::offline_uuid;
use mako_world_v774::{BlockRegistry, ItemRegistry};

const VERSION_ID: &str = "1.21.11";
const ITEM_TAG_DIR: &str = "data/minecraft/tags/item/";
const RECIPE_DIR: &str = "data/minecraft/recipe/";
const ADVANCEMENT_DIR: &str = "data/minecraft/advancement/recipes/";

pub struct Hosted {
    host: TcpHost,
    distances: Arc<Distances>,
}

impl Hosted {
    pub fn address(&self) -> SocketAddr {
        self.host.local_addr()
    }

    /// The player's Render Distance and Simulation Distance, which a running world follows.
    pub fn set_distances(&self, view: i32, simulation: i32) {
        self.distances.set(view, simulation);
    }
}

fn read_registries() -> Option<(BlockRegistry, Option<ItemRegistry>)> {
    let dir = MinecraftDir::locate().ok()?;
    let report = dir.blocks_report_path(VERSION_ID)?;
    let blocks = BlockRegistry::from_file(&report).ok()?;
    let items = ItemRegistry::from_file(&report.with_file_name("items.json")).ok();
    Some((blocks, items))
}

type TagFiles = std::collections::HashMap<String, Vec<String>>;

/// The items of `tag` in their order, with the tags it names in their place.
fn tag_items(files: &TagFiles, tag: &str, depth: u8, items: &ItemRegistry, out: &mut Vec<i32>) {
    for value in files.get(tag).into_iter().flatten() {
        if let Some(inner) = value.strip_prefix('#') {
            if depth > 0 {
                tag_items(files, inner, depth - 1, items, out);
            }
        } else if let Some(id) = items.index(value).map(i32::from)
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
}

/// The item tags of the player's own 1.21.11 jar, which our own server does not send: the recipe
/// book shows what a slot takes by them.
pub(crate) fn item_tags(items: &ItemRegistry) -> Vec<(String, Vec<i32>)> {
    let Some(mut jar) = MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.version(VERSION_ID).ok())
    else {
        return Vec::new();
    };
    let files: TagFiles = jar
        .names_with(ITEM_TAG_DIR, ".json")
        .iter()
        .filter_map(|path| {
            let name = path.strip_prefix(ITEM_TAG_DIR)?.strip_suffix(".json")?;
            let json: serde_json::Value = serde_json::from_slice(&jar.read(path).ok()?).ok()?;
            let values = json["values"].as_array()?;
            let values = values.iter().filter_map(|value| value.as_str());
            Some((
                format!("minecraft:{name}"),
                values.map(str::to_string).collect(),
            ))
        })
        .collect();
    files
        .keys()
        .map(|tag| {
            let mut ids = Vec::new();
            tag_items(&files, tag, 8, items, &mut ids);
            (tag.clone(), ids)
        })
        .collect()
}

/// The crafting recipes of the player's own 1.21.11 jar. Without the jar there is no crafting.
pub(crate) fn read_recipes(items: &ItemRegistry) -> RecipeBook {
    let Some(mut jar) = MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.version(VERSION_ID).ok())
    else {
        log::warn!("the 1.21.11 jar is missing; crafting has no recipes");
        return RecipeBook::empty();
    };
    let paths = jar.names_with(RECIPE_DIR, ".json");
    let files: Vec<(String, Vec<u8>)> = paths
        .iter()
        .zip(jar.read_all(&paths))
        .filter_map(|(path, bytes)| {
            let name = path.strip_prefix(RECIPE_DIR)?.strip_suffix(".json")?;
            Some((format!("minecraft:{name}"), bytes.ok()?))
        })
        .collect();
    // When each recipe unlocks: the recipe advancements of the same jar.
    let paths = jar.names_with(ADVANCEMENT_DIR, ".json");
    let advancements: Vec<Vec<u8>> = jar.read_all(&paths).into_iter().flatten().collect();
    let book = RecipeBook::load_with_unlocks(items, &files, &advancements, &mut |tag| {
        let path = tag.strip_prefix("minecraft:")?;
        jar.read(&format!("data/minecraft/tags/item/{path}.json"))
            .ok()
    });
    log::info!("1.21.11 crafting: {} recipes", book.len());
    book
}

/// The 1.21.11 singleplayer worlds, next to the 1.8.9 `saves` folder.
pub fn saves() -> SavesV774 {
    SavesV774::new(
        MinecraftDir::locate()
            .ok()
            .map(|dir| dir.root().join("saves-1.21.11")),
    )
}

/// Opens a saved world and serves it on `config`. Dropping the result saves it. `nameless` is the
/// name of an owner without an account.
pub fn open_world(
    folder: &str,
    config: HostConfig,
    nameless: Option<&str>,
    blocks: &BlockRegistry,
    items: &ItemRegistry,
    distances: Distances,
) -> Result<Hosted> {
    let distances = Arc::new(distances);
    let blocks = Arc::new(blocks.clone());
    let items = Arc::new(items.clone());
    let config_with_recipes = ServerConfig {
        recipes: Arc::new(read_recipes(&items)),
        distances: Some(distances.clone()),
        one_player: config.bind.ip().is_loopback(),
        ..ServerConfig::default()
    };
    let target = saves()
        .open_locked(folder, blocks.clone(), items)
        .with_context(|| format!("cannot open the world {folder}"))?;
    if let Some(name) = nameless {
        target.hand_over_nameless_player(offline_uuid(name));
    }
    let flat = FlatBlocks::from_registry(&blocks);
    let server = LocalServer::spawn_saved(config_with_recipes, flat, target)
        .context("cannot start the server")?;
    let host = TcpHost::start(server, config)
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    log::info!("1.21.11 world {folder} is open on {}", host.local_addr());
    Ok(Hosted { host, distances })
}

pub fn start(config: HostConfig) -> Result<Hosted> {
    let (flat, server_config) = match read_registries() {
        Some((blocks, items)) => (
            FlatBlocks::from_registry(&blocks),
            ServerConfig {
                item_blocks: items
                    .as_ref()
                    .map(|items| item_blocks(items, &blocks))
                    .unwrap_or_default(),
                recipes: Arc::new(items.as_ref().map_or_else(RecipeBook::empty, read_recipes)),
                ..ServerConfig::default()
            },
        ),
        None => {
            log::warn!("no 1.21.11 reports found; the world uses default block ids");
            (FlatBlocks::default(), ServerConfig::default())
        }
    };
    // The oracle screenshot harness plays in a void, like the oracle's world.
    #[cfg(feature = "dev")]
    let flat = if std::env::var_os("MAKO_SHOT_SCENARIO").is_some() {
        FlatBlocks {
            bedrock: mako_world_v774::AIR,
            dirt: mako_world_v774::AIR,
            grass: mako_world_v774::AIR,
            stone: mako_world_v774::AIR,
        }
    } else {
        flat
    };
    // The real client's default render distance is 12 and its integrated server follows it; the fog
    // and sky fade depend on it, so the harness serves the same.
    #[cfg(feature = "dev")]
    let server_config = if std::env::var_os("MAKO_SHOT_SCENARIO").is_some() {
        ServerConfig {
            view_distance: 12,
            ..server_config
        }
    } else {
        server_config
    };
    let server = LocalServer::spawn(server_config, flat).context("cannot start the server")?;
    let host = TcpHost::start(server, config)
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    log::info!("1.21.11 world is open on {}", host.local_addr());
    Ok(Hosted {
        host,
        distances: Arc::new(Distances::new(8, 8)),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_players_own_jar_gives_the_basic_recipes() {
        let Some((_, Some(items))) = read_registries() else {
            return;
        };
        let book = read_recipes(&items);
        if book.is_empty() {
            return;
        }
        let id = |name: &str| i32::from(items.index(name).unwrap());
        let log = Some(id("minecraft:oak_log"));
        let planks = Some(id("minecraft:oak_planks"));
        let made = |cells: &[Option<i32>], width| {
            book.find(cells, width)
                .map(|crafted| (crafted.item_id, crafted.count))
        };
        assert_eq!(
            made(&[log, None, None, None], 2),
            Some((id("minecraft:oak_planks"), 4))
        );
        assert_eq!(
            made(&[planks, planks, planks, planks], 2),
            Some((id("minecraft:crafting_table"), 1))
        );
        assert_eq!(
            made(&[None, planks, None, planks], 2),
            Some((id("minecraft:stick"), 4))
        );
    }

    #[test]
    fn the_hosted_world_answers_a_server_list_ping() {
        let hosted = start(HostConfig::localhost(0)).unwrap();
        assert!(hosted.address().ip().is_loopback());
        let status = mako_protocol::status::ping_version(
            "127.0.0.1",
            hosted.address().port(),
            Duration::from_secs(10),
            mako_protocol::ProtocolVersion::V1_21_11,
        )
        .unwrap();
        assert_eq!(status.version.map(|v| v.protocol), Some(774));
    }

    #[test]
    fn a_tag_holds_the_items_of_the_tags_it_names_and_a_circle_ends() {
        let items = ItemRegistry::from_items_report(
            br#"{"minecraft:air": {}, "minecraft:a": {}, "minecraft:b": {}, "minecraft:c": {}}"#,
        )
        .unwrap();
        let values = |list: &[&str]| list.iter().map(|value| value.to_string()).collect();
        let files = TagFiles::from([
            (
                "minecraft:all".into(),
                values(&[
                    "minecraft:c",
                    "#minecraft:some",
                    "minecraft:a",
                    "minecraft:no",
                ]),
            ),
            (
                "minecraft:some".into(),
                values(&["minecraft:b", "minecraft:c", "#minecraft:all"]),
            ),
        ]);
        let mut ids = Vec::new();
        tag_items(&files, "minecraft:all", 8, &items, &mut ids);
        let id = |name| items.index(name).map(i32::from).unwrap();
        let expected = ["minecraft:c", "minecraft:b", "minecraft:a"].map(id);
        assert_eq!(ids, expected);
    }
}
