#[allow(unused_imports)]
use mako_client_base::{
    achievements, banner_tex, block_properties, book, border_view, boss, brand, chat, chat_badge,
    chat_history, chat_item, chat_view, chunk_borders, chunk_ram, clipboard, command_block,
    connect_error, crosshair, debug_screen, demo, font, fov, frame_graph, framestats, game_options,
    hand, heads, held_name, hitbox, hud, hud_mods, image_clipboard, items, keybinds, late_input,
    limiter, links, menu_theme, mods, nametag, needles, net_types, owner_badge, picking,
    preview_art, profile_chip, safe_mode, scoreboard_ui, screenshot, screenshot_actions,
    screenshot_panel, screenshot_upload, server_ui, sign_editor, skins, smooth_scroll, statistics,
    stats_data, text, text_field, titles, tooltip, ui_style, unicode_font, v774_settings, visual,
    vitals, wheel, widgets,
};
use mako_client_base::{environment, gpu_start, health_tag, tnt_timer, waypoints};
#[allow(unused_imports)]
use mako_client_cosmetics::{
    cape_cloth, coin_toast, coins, cosmetics, cosmetics_sync, model_cosmetics, store, unlocks,
};
use mako_client_survival::{block_ticks, mobs, survival};
#[allow(unused_imports)]
use mako_client_v774::{
    v774_bob, v774_chat, v774_chat_events, v774_containers, v774_controls, v774_crafting,
    v774_creative, v774_death, v774_debug, v774_effects, v774_end_roll, v774_game, v774_hand,
    v774_host, v774_hud, v774_hud_mods, v774_hurt, v774_icons, v774_item_name, v774_join,
    v774_level_events, v774_loading, v774_mod_menu, v774_motion_sounds, v774_music, v774_options,
    v774_overlay, v774_pack_shop, v774_particles, v774_pause, v774_recipe_book, v774_server_hud,
    v774_shell, v774_sounds, v774_weather, v774_worlds,
};
pub use mako_client_v774::{v774_item_use, v774_player};

mod ambient;
mod animation;
mod anvil;
mod app;
mod beacon_ui;
mod benchmark;
mod beside;
mod block_info;
mod bot;
mod cape_catalog;
mod catalog_icons;
mod commands;
mod containers;
mod crash;
mod enchant_ui;
mod favicon;
#[cfg(feature = "frame-log")]
mod framelog;
mod gear;
mod gpu_recovery;
#[cfg(feature = "dev")]
mod hand_parity;
mod headless;
mod hitbox_blocks;
mod importer;
mod input;
mod lan;
mod language;
#[cfg(feature = "frame-log")]
mod latency;
mod launcher_link;
mod launcher_look;
mod local_windows;
mod lod_source;
mod map_view;
mod menu;
mod mod_menu;
mod mod_preview;
mod mod_profiles;
mod modrinth;
mod net;
mod options;
mod options_menu;
mod os_info;
mod pack_browser;
mod pack_change;
mod pack_menu;
mod pack_sky;
mod packs;
mod particles;
mod peakstone_mods;
mod peakstone_world;
mod perfrec;
mod pickup;
mod plugin_channels;
mod profile_share;
mod projectiles;
mod sandbox;
mod saves;
mod screen_effects;
mod server_sprites;
mod settings;
mod shader_options;
mod shader_packs;
mod sim;
mod snapshot;
mod software_renderer;
mod sound;
mod startup;
mod tab_complete;
mod teardown;
mod telemetry;
mod theme_particles;
mod theme_studio;
mod tile_view;
mod trade_ui;
mod turn_trace;
mod v774_bot;
mod v774_mod_menu_host;
mod version_chip;
mod view;
mod view_bob;
mod view_hurt;
mod wallpaper;
mod weather;
mod world_icon;
mod world_screen;
mod world_sounds;
mod world_start;

use anyhow::{Context, Result, bail};
use app::{App, Capture, Options};
use mako_auth::GameSession;
use mako_protocol::ProtocolVersion;
use net::Target;
use winit::event_loop::ControlFlow;

const OFFLINE_ALLOWED: bool = cfg!(any(debug_assertions, feature = "dev"));

fn may_play_without_sign_in(offline_allowed: bool, benchmark: bool, server: bool) -> bool {
    offline_allowed || (benchmark && !server)
}

/// Development and debug builds only: `MAKO_TEST_PANIC=<stage>` panics when the client reaches that
/// stage (`startup`, `1.8.9` or `1.21.11`, the headless game paths), so a test can check the crash
/// report and the log of a child process. Release builds ignore the variable.
fn test_panic(stage: &str) {
    if cfg!(any(debug_assertions, feature = "dev"))
        && std::env::var("MAKO_TEST_PANIC").is_ok_and(|wanted| wanted == stage)
    {
        log::info!("test panic requested at stage {stage}");
        panic!("test panic requested by MAKO_TEST_PANIC ({stage})");
    }
}

/// Run the graphical client with the command-line arguments of this process.
pub fn run() -> Result<()> {
    let result = run_client();
    if let Err(error) = &result {
        match startup_report(error) {
            Some(text) => telemetry::startup_failed(&text),
            None => telemetry::deliberate_exit(),
        }
        if error.is::<gpu_start::Failure>() {
            log::error!("{error:#}");
            std::process::exit(mako_assets::GRAPHICS_FAILED_EXIT_CODE);
        }
    }
    result
}

/// What a crash report may say about an error that ended the game. A lost or refused connection is no crash, and
/// its text names the server, so nothing is sent for it.
fn startup_report(error: &anyhow::Error) -> Option<String> {
    (!connect_error::is_connection_end(error)).then(|| format!("{error:#}"))
}

/// Whether 1.21.11 starts in the title screen of 1.8.9, also to join a server: then the player comes
/// back to it. A world of its own, a run without a window and a measured one go without.
fn opens_title_screen(has: impl Fn(&str) -> bool, measured: bool) -> bool {
    let alone = ["--benchmark", "--host", "--headless"];
    let alone_with_server = ["--lan", "--freecam"];
    !alone.into_iter().any(&has)
        && !(has("--connect") && (measured || alone_with_server.into_iter().any(&has)))
}

/// A 1.21.11 window without the title screen closed. `App` notes the end of its own runs.
fn ended(result: Result<()>) -> Result<()> {
    if result.is_ok() {
        telemetry::deliberate_exit();
    }
    result
}

fn run_client() -> Result<()> {
    startup::begin();
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,wgpu_hal=off,wgpu_core=warn"),
    )
    .target(env_logger::Target::Pipe(Box::new(
        mako_client_base::crash_log::Tee,
    )))
    .init();

    if let Some(took) = std::env::var(mako_auth::channel::SPAWNED_AT_ENV)
        .ok()
        .and_then(|sent| startup::since_spawn(&sent, std::time::SystemTime::now()))
    {
        log::info!(
            "startup: the program ran {} ms after the launcher started it",
            took.as_millis()
        );
    }
    crash::install();
    // Here and nowhere else: both game versions come through this function.
    mako_sysmem::start_returning_memory();

    test_panic("startup");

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
    if !has("--headless") && value("--screenshot").is_none() {
        startup::read_ahead(
            value("--game-version") == Some(ProtocolVersion::V1_21_11.game_version()),
        );
    }
    let mut game_files = startup::GameFiles::look();
    telemetry::set_started_by(if has("--quick-setup") {
        telemetry::StartedBy::QuickSetup
    } else if session_from_stdin {
        telemetry::StartedBy::Launcher
    } else {
        telemetry::StartedBy::Other
    });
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
        (None, Some(name)) => gpu_recovery::order(mako_render::backend_candidates_preferring(
            parse_backend("--prefer-backend", name)?,
        )),
        (None, None) => gpu_recovery::order(mako_render::backend_candidates()),
    };
    let interactive = !has("--smoke")
        && benchmark.is_none()
        && ["MAKO_FRAME_STATS", "MAKO_SHOT_SCENARIO"]
            .iter()
            .all(|name| std::env::var_os(name).is_none());
    let forced = value("--backend").is_some() || wgpu::Backends::from_env().is_some();
    gpu_start::configure(gpu_start::Choice {
        candidates: backends.clone(),
        chosen: value("--prefer-backend")
            .map(wgpu::Backends::from_comma_list)
            // Not where a lost device already put another one first.
            .filter(|chosen| !forced && backends.first() == Some(chosen)),
        forced,
        dir: menu::config_dir().filter(|_| interactive && !forced),
        version: env!("MAKO_RELEASE_VERSION"),
        interactive,
    });
    if session.is_none() && OFFLINE_ALLOWED && benchmark.is_none() {
        log::warn!(
            "No Minecraft account: this development build plays offline as {}. Online servers will refuse to let you in; start the client from Mako Launcher (cargo build --release -p mako-client -p mako-launcher, then ./target/release/mako-launcher) and sign in to play on them.",
            value("--name").unwrap_or("MakoDev")
        );
    }
    if session.is_none()
        && !may_play_without_sign_in(
            OFFLINE_ALLOWED,
            benchmark.is_some(),
            value("--connect").is_some(),
        )
    {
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
    v774_mod_menu::set_mod_menu_host(v774_mod_menu_host::host);
    v774_pack_shop::set_pack_shop(pack_browser::v774_shop);
    v774_shell::set_load_gate(startup::wait_on_few_cores);
    v774_game::set_activity_hook(|code| {
        telemetry::heartbeat(telemetry::Activity::from_code(code));
    });
    let measured = ["MAKO_FRAME_STATS", "MAKO_SHOT_SCENARIO"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    let wants_title = opens_title_screen(has, measured);
    let modern = game_version == ProtocolVersion::V1_21_11 && wants_title && game_files.found();
    if game_version == ProtocolVersion::V1_21_11 && !modern {
        // A benchmark without a server to join measures a world of its own.
        let hosting = has("--host") || (benchmark.is_some() && connect.is_none());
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
            let start = v774_game::Start::Singleplayer(player);
            return ended(v774_game::run(start, has("--freecam")));
        }
        let mut hosted = None;
        let target = match connect {
            Some(mut target) => {
                target.record_packets = has("--record-packets");
                target
            }
            None => {
                let port = if benchmark.is_none() {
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
            let stats = benchmark.map(|settings| {
                framestats::FrameStats::benchmark(
                    settings.warmup,
                    settings.seconds,
                    Some(settings.size),
                    settings.fullscreen,
                )
            });
            let cosmetics = if stats.is_none() {
                app::cosmetics_without_title(session)
            } else {
                cosmetics_sync::CosmeticsSync::disabled()
            };
            if wants_title {
                return ended(v774_game::run_join(target, cosmetics));
            }
            let start = v774_game::Start::Connect(target);
            return ended(v774_game::run_with(
                start,
                has("--freecam"),
                stats,
                cosmetics,
            ));
        }
        let seconds = value("--seconds")
            .map(str::parse)
            .transpose()
            .context("invalid --seconds")?
            .unwrap_or(15);
        log::info!("starting the 1.21.11 headless game");
        test_panic("1.21.11");
        if let Some(path) = value("--bot-route") {
            let route = bot::route::Route::load(std::path::Path::new(path))?;
            let seconds = value("--seconds")
                .map(str::parse)
                .transpose()
                .context("invalid --seconds")?
                .unwrap_or(600);
            return v774_bot::run(&target, Some(&route), seconds, path);
        }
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
            scroll: value("--scroll").and_then(|v| v.parse().ok()),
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
        log::info!("starting the 1.8.9 headless game");
        test_panic("1.8.9");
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

    let has_game_files = has("--checker") || benchmark.is_some() || game_files.found();
    if OFFLINE_ALLOWED && !has_game_files {
        log::warn!(
            "The Minecraft 1.8.9 files were not found, so blocks show placeholder textures. Run Mako Launcher once (cargo build --release -p mako-client -p mako-launcher, then ./target/release/mako-launcher), sign in and press Play: it downloads them from Mojang."
        );
    }
    if !OFFLINE_ALLOWED && !has_game_files {
        log::error!(
            "The Minecraft 1.8.9 files were not found. Open Mako Launcher and press Play, and it downloads them from Mojang."
        );
        telemetry::startup_failed("the Minecraft 1.8.9 files were not found");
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
        modern,
        closed_versions: args
            .windows(2)
            .filter(|pair| pair[0] == "--closed-version")
            .map(|pair| pair[1].clone())
            .collect(),
    };

    startup::mark("arguments read");
    mako_render::allow_atlas_pages_by_memory();
    let event_loop = mako_client_base::platform_input::GameLoop::new()?;
    let mut app = App::new(options);
    startup::mark("app created");
    event_loop.set_control_flow(ControlFlow::Poll);
    startup::mark("event loop created");
    app.open_graphics_early();
    mako_sysmem::quit::listen();
    event_loop.run_app(&mut app)?;
    app.finish()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod startup_report_tests {
    use super::*;

    #[test]
    fn a_direct_join_of_1_21_11_has_the_title_screen_to_come_back_to() {
        let opens = |args: &str, measured| {
            let args: Vec<_> = args.split_whitespace().collect();
            opens_title_screen(|flag| args.contains(&flag), measured)
        };
        assert!(opens("", false));
        assert!(opens("--connect mc.example.org", false));
        assert!(opens(
            "--connect h --safe-mode --prefer-backend vulkan --no-vsync",
            false
        ));
        // These draw nothing, open a world of their own or are measured: no menu may get in between.
        for other in ["--headless", "--host", "--benchmark", "--lan", "--freecam"] {
            assert!(!opens(&format!("--connect h {other}"), false), "{other}");
        }
        assert!(!opens("--connect h", true));
        assert!(opens("", true));
        for other in ["--headless", "--host", "--benchmark"] {
            assert!(!opens(other, false), "{other}");
        }
    }

    #[test]
    fn a_release_build_without_a_session_only_measures_its_own_world() {
        assert!(may_play_without_sign_in(false, true, false));
        assert!(!may_play_without_sign_in(false, true, true));
        assert!(!may_play_without_sign_in(false, false, false));
        assert!(!may_play_without_sign_in(false, false, true));
        assert!(may_play_without_sign_in(true, false, true));
    }

    #[test]
    fn a_failed_or_ended_connection_is_not_reported() {
        let target = Target::parse("127.0.0.1:1", "Steve").unwrap();
        let options = mako_protocol::v774::ConnectOptions::default();
        let refused = v774_join::connect(&target, &options).err().unwrap();
        assert!(format!("{refused:#}").starts_with("cannot configure 127.0.0.1:1: "));
        assert_eq!(startup_report(&refused), None);
        let refused = net::NetSession::connect(&target).err().unwrap();
        assert!(format!("{refused:#}").starts_with("cannot join 127.0.0.1:1: "));
        assert_eq!(startup_report(&refused), None);
        assert_eq!(
            startup_report(&anyhow::anyhow!("no graphics card")).as_deref(),
            Some("no graphics card")
        );
    }
}
