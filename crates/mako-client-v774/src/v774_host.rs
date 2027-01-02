use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use mako_assets::MinecraftDir;
use mako_auth::Endpoints;
use mako_integrated_server::v774::{
    Advancements, Distances, FlatBlocks, Guests, HostConfig, LanDoor, LocalServer, OpenWorld,
    Pause, PlayerMode, RecipeBook, SavesV774, ServerConfig, SpawnLists, TcpHost, VanillaFiles,
    item_blocks,
};
use mako_protocol::v774::address::offline_uuid;
use mako_world_v774::{BlockRegistry, ItemRegistry};

const VERSION_ID: &str = "1.21.11";
const ITEM_TAG_DIR: &str = "data/minecraft/tags/item/";
const RECIPE_DIR: &str = "data/minecraft/recipe/";
const ADVANCEMENT_DIR: &str = "data/minecraft/advancement/";
const UNLOCK_DIR: &str = "data/minecraft/advancement/recipes/";
/// The tabs of the screen, from the first to the last.
const TABS: [&str; 5] = [
    "minecraft:story/root",
    "minecraft:nether/root",
    "minecraft:end/root",
    "minecraft:adventure/root",
    "minecraft:husbandry/root",
];
const BIOME_DIR: &str = "data/minecraft/worldgen/biome/";

pub struct Hosted {
    /// Open to the network until the world closes; goes before the host.
    door: Option<LanDoor>,
    host: TcpHost,
    distances: Arc<Distances>,
    pause: Arc<Pause>,
    name: String,
    /// The world's name among the waypoints.
    pub waypoints: String,
    owner: Guests,
}

/// What the waypoints of the player's own world are kept under. No world of 1.8.9 has a slash in
/// its name, and the time tells a new world from a deleted one that had the same folder.
pub fn waypoints_name(folder: &str, created: i64) -> String {
    format!("{VERSION_ID}/{created}/{folder}")
}

impl Hosted {
    pub fn address(&self) -> SocketAddr {
        self.host.local_addr()
    }

    /// What the world lets its owner do.
    pub fn owner(&self) -> Guests {
        self.owner
    }

    /// Lets others from the network in on `port`, where the list of LAN worlds shows this one as
    /// `<player> - <world>`. The player's `account` is the one the guests see the skin of.
    pub fn open_to_lan(
        &mut self,
        player: &str,
        account: Option<String>,
        guests: Guests,
        port: u16,
    ) -> Result<()> {
        let world = OpenWorld {
            owner: player.to_owned(),
            motd: format!("{player} - {}", self.name),
            guests,
            ask: crate::v774_accounts::ask_at(Endpoints::default()),
            skin: crate::v774_accounts::skin_at(Endpoints::default(), account),
        };
        self.door = Some(
            self.host
                .open_to_lan(HostConfig::lan(port), world)
                .with_context(|| format!("cannot listen on port {port}"))?,
        );
        Ok(())
    }

    /// The player's Render Distance and Simulation Distance, which a running world follows.
    pub fn set_distances(&self, view: i32, simulation: i32) {
        self.distances.set(view, simulation);
    }

    /// Whether the player wants the world to stand still. True once it does: somebody else who
    /// plays in it keeps it going.
    pub fn pause(&self, wanted: bool) -> bool {
        self.pause.want(wanted);
        wanted && self.pause.stands()
    }
}

fn read_registries() -> Option<(BlockRegistry, Option<ItemRegistry>)> {
    let dir = MinecraftDir::locate().ok()?;
    let report = dir.blocks_report_path(VERSION_ID)?;
    let blocks = BlockRegistry::from_file(&report).ok()?;
    let items = ItemRegistry::from_file(&report.with_file_name("items.json")).ok();
    Some((blocks, items))
}

fn vanilla_files() -> Option<VanillaFiles> {
    let dir = MinecraftDir::locate().ok()?;
    let report = dir.blocks_report_path(VERSION_ID)?;
    Some(VanillaFiles {
        jar: dir.version_jar_path(VERSION_ID).ok()?,
        biome_parameters: report
            .parent()?
            .join("biome_parameters/minecraft/overworld.json"),
    })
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
    let paths = jar.names_with(UNLOCK_DIR, ".json");
    let advancements: Vec<Vec<u8>> = jar.read_all(&paths).into_iter().flatten().collect();
    let book = RecipeBook::load_with_unlocks(items, &files, &advancements, &mut |tag| {
        let path = tag.strip_prefix("minecraft:")?;
        jar.read(&format!("data/minecraft/tags/item/{path}.json"))
            .ok()
    });
    log::info!("1.21.11 crafting: {} recipes", book.len());
    book
}

/// The advancements of the player's own 1.21.11 jar without those that only unlock recipes, which
/// `read_recipes` reads.
pub(crate) fn read_advancements(items: &ItemRegistry) -> Advancements {
    let Some(mut jar) = MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.version(VERSION_ID).ok())
    else {
        log::warn!("the 1.21.11 jar is missing; there are no advancements");
        return Advancements::default();
    };
    let mut paths = jar.names_with(ADVANCEMENT_DIR, ".json");
    paths.retain(|path| !path.starts_with(UNLOCK_DIR));
    let mut files: Vec<(String, Vec<u8>)> = paths
        .iter()
        .zip(jar.read_all(&paths))
        .filter_map(|(path, bytes)| {
            let name = path.strip_prefix(ADVANCEMENT_DIR)?.strip_suffix(".json")?;
            Some((format!("minecraft:{name}"), bytes.ok()?))
        })
        .collect();
    files.sort_by_key(|(name, _)| {
        TABS.iter()
            .position(|tab| tab == name)
            .unwrap_or(TABS.len())
    });
    let all = Advancements::read(&files, items, &mut |tag| {
        let path = tag.strip_prefix("minecraft:")?;
        jar.read(&format!("data/minecraft/tags/item/{path}.json"))
            .ok()
    });
    log::info!("1.21.11 advancements: {}", all.len());
    all
}

/// What appears in which biome, from the player's own 1.21.11 jar.
fn read_spawn_lists() -> SpawnLists {
    let Some(mut jar) = MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.version(VERSION_ID).ok())
    else {
        log::warn!("the 1.21.11 jar is missing; every biome has the mobs of the plains");
        return SpawnLists::default();
    };
    let paths = jar.names_with(BIOME_DIR, ".json");
    let files = jar.read_all(&paths);
    SpawnLists::read(paths.iter().zip(&files).filter_map(|(path, file)| {
        let name = path.strip_prefix(BIOME_DIR)?.strip_suffix(".json")?;
        Some((name, file.as_ref().ok()?.as_slice()))
    }))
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
    let pause = Arc::new(Pause::default());
    let blocks = Arc::new(blocks.clone());
    let items = Arc::new(items.clone());
    let config_with_recipes = ServerConfig {
        recipes: Arc::new(read_recipes(&items)),
        advancements: Arc::new(read_advancements(&items)),
        spawns: Arc::new(read_spawn_lists()),
        data: crate::v774_host_data::read_game_data(),
        distances: Some(distances.clone()),
        pause: pause.clone(),
        one_player: config.bind.ip().is_loopback(),
        ..ServerConfig::default()
    };
    let mut target = saves()
        .open_locked(folder, blocks.clone(), items)
        .with_context(|| format!("cannot open the world {folder}"))?;
    if let Some(name) = nameless {
        target.hand_over_nameless_player(offline_uuid(name));
    }
    target.vanilla = vanilla_files();
    let name = target.meta.name.clone();
    let waypoints = waypoints_name(folder, target.meta.created);
    let owner = Guests {
        mode: target.meta.game_mode.into(),
        commands: target.meta.allows_commands(),
    };
    let flat = FlatBlocks::from_registry(&blocks);
    let server = LocalServer::spawn_saved(config_with_recipes, flat, target)
        .context("cannot start the server")?;
    let host = TcpHost::start(server, config)
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    log::info!("1.21.11 world {folder} is open on {}", host.local_addr());
    Ok(Hosted {
        door: None,
        host,
        distances,
        pause,
        name,
        waypoints,
        owner,
    })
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
                advancements: Arc::new(items.as_ref().map(read_advancements).unwrap_or_default()),
                spawns: Arc::new(read_spawn_lists()),
                data: crate::v774_host_data::read_game_data(),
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
    let pause = server_config.pause.clone();
    let server = LocalServer::spawn(server_config, flat).context("cannot start the server")?;
    let host = TcpHost::start(server, config)
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    log::info!("1.21.11 world is open on {}", host.local_addr());
    Ok(Hosted {
        door: None,
        host,
        distances: Arc::new(Distances::new(8, 8)),
        pause,
        name: String::new(),
        waypoints: String::new(),
        owner: Guests {
            mode: PlayerMode::Creative,
            commands: false,
        },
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
