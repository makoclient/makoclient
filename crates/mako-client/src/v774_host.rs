use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use mako_assets::MinecraftDir;
use mako_integrated_server::v774::{
    FlatBlocks, HostConfig, LocalServer, RecipeBook, SavesV774, ServerConfig, TcpHost, item_blocks,
};
use mako_world_v774::{BlockRegistry, ItemRegistry};

const VERSION_ID: &str = "1.21.11";
const RECIPE_DIR: &str = "data/minecraft/recipe/";

pub struct Hosted {
    host: TcpHost,
}

impl Hosted {
    pub fn address(&self) -> SocketAddr {
        self.host.local_addr()
    }
}

fn read_registries() -> Option<(BlockRegistry, Option<ItemRegistry>)> {
    let dir = MinecraftDir::locate().ok()?;
    let report = dir.blocks_report_path(VERSION_ID)?;
    let blocks = BlockRegistry::from_file(&report).ok()?;
    let items = ItemRegistry::from_file(&report.with_file_name("items.json")).ok();
    Some((blocks, items))
}

/// The crafting recipes of the player's own 1.21.11 jar. Without the jar there is no crafting.
fn read_recipes(items: &ItemRegistry) -> RecipeBook {
    let Some(mut jar) = MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.version(VERSION_ID).ok())
    else {
        log::warn!("the 1.21.11 jar is missing; crafting has no recipes");
        return RecipeBook::empty();
    };
    let files: Vec<Vec<u8>> = jar
        .names_with(RECIPE_DIR, ".json")
        .iter()
        .filter_map(|path| jar.read(path).ok())
        .collect();
    let book = RecipeBook::load(items, &files, &mut |tag| {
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

/// Opens a saved world and serves it on `config`. Dropping the result saves it.
pub fn open_world(folder: &str, config: HostConfig) -> Result<Hosted> {
    let (blocks, items) =
        read_registries().context("the 1.21.11 block and item lists are missing")?;
    let blocks = Arc::new(blocks);
    let items = Arc::new(items.unwrap_or_else(ItemRegistry::empty));
    let config_with_recipes = ServerConfig {
        recipes: Arc::new(read_recipes(&items)),
        ..ServerConfig::default()
    };
    let target = saves()
        .open_locked(folder, blocks.clone(), items)
        .with_context(|| format!("cannot open the world {folder}"))?;
    let flat = FlatBlocks::from_registry(&blocks);
    let server = LocalServer::spawn_saved(config_with_recipes, flat, target)
        .context("cannot start the server")?;
    let host = TcpHost::start(server, config)
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    log::info!("1.21.11 world {folder} is open on {}", host.local_addr());
    Ok(Hosted { host })
}

pub fn start(config: HostConfig) -> Result<Hosted> {
    let (flat, server_config) = match read_registries() {
        Some((blocks, items)) => {
            let items = Arc::new(items.unwrap_or_else(ItemRegistry::empty));
            let blocks = Arc::new(blocks);
            (
                FlatBlocks::from_registry(&blocks),
                ServerConfig {
                    item_blocks: item_blocks(&items, &blocks),
                    recipes: Arc::new(read_recipes(&items)),
                    items,
                    blocks,
                    ..ServerConfig::default()
                },
            )
        }
        None => {
            log::warn!("no 1.21.11 reports found; the world uses default block ids");
            (FlatBlocks::default(), ServerConfig::default())
        }
    };
    let server = LocalServer::spawn(server_config, flat).context("cannot start the server")?;
    let host = TcpHost::start(server, config)
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    log::info!("1.21.11 world is open on {}", host.local_addr());
    Ok(Hosted { host })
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
        assert_eq!(status.version.protocol, 774);
    }
}
