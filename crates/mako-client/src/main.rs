mod achievements;
mod ambient;
mod animation;
mod anvil;
mod app;
mod banner_tex;
mod beacon_ui;
mod benchmark;
mod block_info;
mod block_properties;
mod block_ticks;
mod book;
mod border_view;
mod boss;
mod bot;
mod brand;
mod cape_catalog;
mod catalog_icons;
mod chat;
mod chat_badge;
mod chat_history;
mod chat_item;
mod chat_view;
mod chunk_borders;
mod chunk_ram;
mod clipboard;
mod coin_pill;
mod coins;
mod commands;
mod containers;
mod cosmetics;
mod cosmetics_sync;
mod crash;
mod crash_log;
mod crosshair;
mod debug_screen;
mod demo;
mod enchant_book;
mod enchant_ui;
mod environment;
mod favicon;
mod font;
mod fov;
mod frame_graph;
#[cfg(feature = "frame-log")]
mod framelog;
mod framestats;
mod game_options;
mod gear;
mod hand;
#[cfg(feature = "dev")]
mod hand_parity;
mod headless;
mod heads;
mod health_tag;
mod held_name;
mod hitbox;
mod hud;
mod hud_mods;
mod image_clipboard;
mod importer;
mod input;
mod items;
mod keybinds;
mod lan;
mod language;
#[cfg(feature = "frame-log")]
mod latency;
mod launcher_link;
mod limiter;
mod links;
mod local_windows;
mod lod_source;
mod map_view;
mod menu;
mod menu_theme;
mod mobs;
mod mod_menu;
mod mod_preview;
mod mod_profiles;
mod model_cosmetics;
mod modrinth;
mod mods;
mod nametag;
mod needles;
mod net;
mod options;
mod options_menu;
mod os_info;
mod pack_browser;
mod pack_cache;
mod pack_menu;
mod packs;
mod particles;
mod peakstone_mods;
mod peakstone_world;
mod perfrec;
mod pickup;
mod plugin_channels;
mod profile_chip;
mod projectiles;
mod safe_mode;
mod sandbox;
mod saves;
mod scoreboard_ui;
mod screen_effects;
mod screenshot;
mod screenshot_actions;
mod screenshot_panel;
mod screenshot_upload;
mod server_ui;
mod settings;
mod sign_editor;
mod sim;
mod skins;
mod smooth_scroll;
mod snapshot;
mod sound;
mod startup;
mod statistics;
mod stats_data;
mod store;
mod survival;
mod tab_complete;
mod table_books;
mod teardown;
mod telemetry;
mod text;
mod text_field;
mod tile_view;
mod titles;
mod tnt_timer;
mod tooltip;
mod trade_ui;
mod turn_trace;
mod ui_style;
mod unicode_font;
mod v774_chat;
mod v774_containers;
mod v774_controls;
mod v774_crafting;
mod v774_creative;
mod v774_death;
mod v774_debug;
mod v774_effects;
mod v774_game;
mod v774_hand;
mod v774_host;
mod v774_hud;
mod v774_icons;
mod v774_item_use;
mod v774_join;
mod v774_options;
mod v774_overlay;
mod v774_particles;
mod v774_pause;
mod v774_player;
mod v774_server_hud;
mod v774_settings;
mod v774_sounds;
mod v774_worlds;
mod view;
mod view_bob;
mod view_hurt;
mod visual;
mod vitals;
mod wallpaper;
mod waypoints;
mod weather;
mod widgets;
mod world_icon;
mod world_screen;
mod world_sounds;
mod world_start;

use anyhow::{Context, Result, bail};
use app::{App, Capture, Options};
use mako_auth::GameSession;
use mako_protocol::ProtocolVersion;
use net::Target;
use winit::event_loop::{ControlFlow, EventLoop};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const OFFLINE_ALLOWED: bool = cfg!(any(debug_assertions, feature = "dev"));

fn main() -> Result<()> {
    startup::begin();
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,wgpu_hal=off,wgpu_core=warn"),
    )
    .target(env_logger::Target::Pipe(Box::new(crash_log::Tee)))
    .init();

    crash::install();

    #[cfg(feature = "dev")]
    if std::env::var_os("MAKO_TEST_PANIC").is_some() {
        panic!("test panic requested by MAKO_TEST_PANIC");
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let session_from_stdin = has("--session-from-stdin");
    if session_from_stdin && std::env::var_os(mako_auth::channel::LINK_ENV).is_some() {
        let _ = mako_auth::channel::write_ready(std::io::stdout().lock());
    }
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    telemetry::start(telemetry::Consent {
        analytics: has("--analytics"),
        crash_reports: !has("--no-crash-reports"),
        daily_count: has("--daily-count"),
    });
    if has("--safe-mode") {
        safe_mode::enter();
    }
    let session = if session_from_stdin {
        Some(
            GameSession::read_from(&mut std::io::stdin().lock())
                .context("cannot read the session from the launcher")?,
        )
    } else {
        None
    };
    let mut benchmark = has("--benchmark")
        .then(|| benchmark::Settings::parse(|flag| value(flag).map(String::from), has))
        .transpose()?;
    if session.is_none()
        && !OFFLINE_ALLOWED
        && let Some(benchmark) = &mut benchmark
    {
        benchmark.limit_without_sign_in();
    }
    let backend = value("--backend").map(String::from).or_else(|| {
        benchmark
            .as_ref()
            .and_then(|settings| settings.backend.clone())
    });
    let parse_backend = |flag: &str, name: &str| {
        let backends = wgpu::Backends::from_comma_list(name);
        if backends.is_empty() {
            bail!("unknown {flag} {name}; use dx12, vulkan, metal or gl");
        }
        Ok(backends)
    };
    let backends = match (backend, value("--prefer-backend")) {
        (Some(name), _) => vec![parse_backend("--backend", &name)?],
        (None, Some(name)) => {
            mako_render::backend_candidates_preferring(parse_backend("--prefer-backend", name)?)
        }
        (None, None) => mako_render::backend_candidates(),
    };
    if session.is_none() && OFFLINE_ALLOWED && benchmark.is_none() {
        log::warn!(
            "No Minecraft account: this development build plays offline as {}. Online servers will refuse to let you in; start the client from Mako Launcher (cargo build --release -p mako-client -p mako-launcher, then ./target/release/mako-launcher) and sign in to play on them.",
            value("--name").unwrap_or("MakoDev")
        );
    }
    if session.is_none() && !OFFLINE_ALLOWED && benchmark.is_none() {
        bail!(
            "Start Mako Client from the launcher and sign in with a Microsoft account that owns Minecraft: Java Edition."
        );
    }
    let name = session
        .as_ref()
        .map_or(value("--name").unwrap_or("MakoDev"), |s| s.name.as_str());
    let connect = value("--connect")
        .map(|address| Target::parse(address, name))
        .transpose()?
        .map(|target| target.with_session(session.clone()));

    let game_version = match value("--game-version") {
        None => ProtocolVersion::V1_8_9,
        Some(id) => ProtocolVersion::from_game_version(id)
            .with_context(|| format!("unknown --game-version {id}; use 1.8.9 or 1.21.11"))?,
    };
    telemetry::set_game(game_version.game_version());
    if game_version == ProtocolVersion::V1_21_11 {
        let hosting = has("--host");
        if connect.is_some() && (hosting || has("--lan")) {
            bail!("--host and --lan open your own world; do not combine them with --connect");
        }
        if has("--lan") && !hosting {
            bail!("--lan only works together with --host");
        }
        if connect.is_none() && has("--headless") {
            bail!("--game-version 1.21.11 --headless needs --connect <host[:port]>");
        }
        if connect.is_none() && !hosting && !has("--headless") {
            let player = Target::parse("127.0.0.1", name)?.with_session(session.clone());
            return v774_game::run(v774_game::Start::Singleplayer(player), has("--freecam"));
        }
        let mut hosted = None;
        let target = match connect {
            Some(target) => target,
            None => {
                let port = if hosting {
                    value("--host-port")
                        .map(str::parse)
                        .transpose()
                        .context("invalid --host-port")?
                        .unwrap_or(mako_integrated_server::v774::DEFAULT_PORT)
                } else {
                    0
                };
                let config = if has("--lan") {
                    mako_integrated_server::v774::HostConfig::lan(port)
                } else {
                    mako_integrated_server::v774::HostConfig::localhost(port)
                };
                let world = v774_host::start(config)?;
                let address = format!("127.0.0.1:{}", world.address().port());
                hosted = Some(world);
                Target::parse(&address, name)?.with_session(session.clone())
            }
        };
        let _hosted = hosted;
        if !has("--headless") {
            return v774_game::run(v774_game::Start::Connect(target), has("--freecam"));
        }
        let seconds = value("--seconds")
            .map(str::parse)
            .transpose()
            .context("invalid --seconds")?
            .unwrap_or(15);
        return v774_join::run(&target, seconds);
    }
    if let Some(path) = value("--screenshot") {
        let size = value("--size").unwrap_or("1280x720");
        let (width, height) = size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .filter(|&(w, h): &(u32, u32)| (1..=8192).contains(&w) && (1..=8192).contains(&h))
            .context("--size must look like 1280x720")?;
        let scene = snapshot::Scene {
            name: value("--scene"),
            cursor: value("--cursor").and_then(|v| {
                let (x, y) = v.split_once(',')?;
                Some((x.parse().ok()?, y.parse().ok()?))
            }),
            skin: value("--skin").map(std::path::Path::new),
            cape: value("--cape").map(std::path::Path::new),
        };
        return snapshot::run(std::path::Path::new(path), width, height, &scene);
    }

    if has("--headless") {
        let scenario_name = value("--bot");
        let route_path = value("--bot-route");
        let route = route_path
            .map(|path| bot::route::Route::load(std::path::Path::new(path)))
            .transpose()?;
        if connect.is_none() && scenario_name.is_none() && route.is_none() {
            bail!(
                "--headless needs --connect <host[:port]>, --bot <scenario> or --bot-route <file>"
            );
        }
        let scenario_name = scenario_name.unwrap_or("idle");
        let scenario = bot::Scenario::parse(scenario_name)?;
        let seconds = value("--seconds")
            .map(str::parse)
            .transpose()
            .context("invalid --seconds")?
            .unwrap_or(if route.is_some() { 600 } else { 15 });
        return headless::run(&headless::Config {
            target: connect.as_ref(),
            seconds,
            scenario,
            scenario_name: route_path.unwrap_or(scenario_name),
            route: route.as_ref(),
        });
    }

    let capture = value("--capture")
        .map(|path| -> Result<Capture> {
            let mut capture = Capture::new(path.into());
            if let Some(frames) = value("--capture-after") {
                capture.after_frames = frames.parse().context("invalid --capture-after")?;
            }
            capture.hold_tab = has("--capture-tab");
            capture.open_chat = has("--capture-chat");
            capture.perspective = match value("--capture-view") {
                Some("back") => view::Perspective::Back,
                Some("front") => view::Perspective::Front,
                _ => view::Perspective::First,
            };
            Ok(capture)
        })
        .transpose()?;

    let has_game_files = has("--checker")
        || benchmark.is_some()
        || mako_assets::MinecraftDir::locate().is_ok_and(|dir| dir.has_game_files());
    if OFFLINE_ALLOWED && !has_game_files {
        log::warn!(
            "The Minecraft 1.8.9 files were not found, so blocks show placeholder textures. Run Mako Launcher once (cargo build --release -p mako-client -p mako-launcher, then ./target/release/mako-launcher), sign in and press Play: it downloads them from Mojang."
        );
    }
    if !OFFLINE_ALLOWED && !has_game_files {
        log::error!(
            "The Minecraft 1.8.9 files were not found. Open Mako Launcher and press Play, and it downloads them from Mojang."
        );
        std::process::exit(mako_assets::MISSING_FILES_EXIT_CODE);
    }

    let options = Options {
        smoke: has("--smoke"),
        checker: has("--checker"),
        vsync: !has("--no-vsync") && benchmark.is_none(),
        singleplayer: has("--singleplayer") && (OFFLINE_ALLOWED || session.is_some()),
        connect,
        name: name.to_string(),
        capture,
        session,
        benchmark,
        backends,
        record_packets: has("--record-packets"),
    };

    startup::mark("arguments read");
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    startup::mark("event loop created");
    let mut app = App::new(options);
    startup::mark("app created");
    event_loop.run_app(&mut app)?;
    app.finish()
}
