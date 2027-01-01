//! The 1.21.11 game: join, world, player, HUD, containers, options and the rest of the `v774_*`
//! modules. Kept in its own crate so that an edit in the shell does not recompile it.

#![allow(clippy::new_without_default, clippy::len_without_is_empty)]

// Paths such as `crate::font::X` keep working inside this crate.
pub use mako_client_base::{
    achievements, banner_tex, block_properties, book, border_view, boss, brand, chat, chat_badge,
    chat_history, chat_item, chat_view, chunk_borders, chunk_ram, clipboard, connect_error,
    crosshair, debug_screen, demo, font, fov, frame_graph, framestats, game_options, hand, heads,
    held_name, hitbox, hud, hud_mods, image_clipboard, items, keybinds, limiter, links, menu_theme,
    mods, nametag, needles, net_types, now_playing, owner_badge, picking, preview_art,
    profile_chip, safe_mode, scoreboard_ui, screenshot, screenshot_actions, screenshot_panel,
    screenshot_upload, server_packs, server_ui, sign_editor, skins, smooth_scroll, startup,
    statistics, stats_data, text, text_field, titles, tooltip, ui_style, unicode_font,
    v774_settings, visual, vitals, wheel, widgets,
};
pub use mako_client_base::{environment, health_tag, tnt_timer, waypoints};

pub mod ride_ready;
pub mod v774_accounts;
pub mod v774_advancements;
pub mod v774_adventure;
pub mod v774_ambient;
pub mod v774_block_noises;
pub mod v774_bob;
pub mod v774_book;
pub mod v774_border;
pub mod v774_captions;
pub mod v774_chat;
pub mod v774_chat_events;
pub mod v774_click_sounds;
pub mod v774_command_block;
mod v774_command_faults;
mod v774_command_line;
pub mod v774_configuration;
pub mod v774_containers;
pub mod v774_controls;
mod v774_corrections;
pub mod v774_crafting;
pub mod v774_creative;
pub mod v774_credits;
pub mod v774_death;
pub mod v774_debug;
mod v774_debug_charts;
mod v774_debug_options;
mod v774_debug_world;
pub mod v774_demo;
mod v774_devices;
pub mod v774_dialog;
pub mod v774_displays;
pub mod v774_draw_range;
pub mod v774_dynamic_icons;
pub mod v774_edit;
pub mod v774_effect_colors;
pub mod v774_effect_list;
pub mod v774_effects;
pub mod v774_elder;
pub mod v774_end_roll;
pub mod v774_entity_events;
pub mod v774_event_particles;
pub mod v774_event_sounds;
mod v774_focus;
pub mod v774_frames;
pub mod v774_game;
pub mod v774_game_events;
pub mod v774_glint_sprites;
pub mod v774_gui_stand;
pub mod v774_hand;
pub mod v774_hand_motion;
pub mod v774_held_name;
pub mod v774_host;
pub mod v774_host_data;
pub mod v774_hud;
pub mod v774_hud_mods;
pub mod v774_hurt;
pub mod v774_icons;
pub mod v774_item_attack;
pub mod v774_item_looks;
pub mod v774_item_name;
pub mod v774_item_use;
pub mod v774_join;
pub mod v774_key_names;
pub mod v774_known_data;
pub mod v774_lan;
pub mod v774_level_events;
mod v774_lightning;
pub mod v774_loading;
pub mod v774_locator;
pub mod v774_loop_sounds;
pub mod v774_menu_keys;
pub mod v774_mob_particles;
pub mod v774_mob_sounds;
pub mod v774_mod_menu;
pub mod v774_more_particles;
pub mod v774_motion_sounds;
pub mod v774_music;
mod v774_offers;
pub mod v774_option_tips;
pub mod v774_options;
pub mod v774_overlay;
mod v774_own_teleport;
pub mod v774_pack_screen;
pub mod v774_pack_shop;
pub mod v774_packs;
pub mod v774_particles;
pub mod v774_pause;
pub mod v774_pictures;
pub mod v774_plant_noises;
pub mod v774_player;
pub mod v774_recipe_book;
pub mod v774_registry_particles;
pub mod v774_reload;
pub mod v774_saved_hotbars;
mod v774_sent;
pub mod v774_server_hud;
pub mod v774_server_packs;
pub mod v774_server_screens;
pub mod v774_shell;
#[cfg(feature = "dev")]
mod v774_shot_deaths;
#[cfg(feature = "dev")]
mod v774_shot_mounts;
pub mod v774_shot_trails;
#[cfg(feature = "dev")]
pub mod v774_shots;
#[cfg(feature = "dev")]
mod v774_shots_items;
#[cfg(feature = "dev")]
mod v774_shots_snbt;
pub mod v774_sight;
pub mod v774_sign_text;
pub mod v774_sounds;
pub mod v774_special_items;
pub mod v774_spectator_menu;
pub mod v774_spectator_view;
mod v774_suggest;
mod v774_switcher;
pub mod v774_text_area;
pub mod v774_text_objects;
pub mod v774_titles;
pub mod v774_toasts;
pub mod v774_tooltip;
pub mod v774_view;
pub mod v774_weather;
mod v774_world_backup;
pub mod v774_world_change;
pub mod v774_world_letters;
pub mod v774_worlds;
