use std::path::PathBuf;
use std::time::{Duration, Instant};

use mako_mods::{
    COSMETICS, ClickRate, Combo, Cooldown, Cooldowns, FreeLook, KillTracker, ModConfig,
    ServerPolicy, SneakToggle, SprintToggle, Stopwatch, Zoom, control, player_file,
};
use mako_protocol::play::ClientPacket;
use mako_protocol::play::serverbound::PluginMessage;
use mako_world::Effects;

use crate::chunk_borders::ChunkBorders;
use crate::crosshair::Crosshair;
use crate::debug_screen;
use crate::hitbox::HitboxColors;
use crate::hud_mods::{POTION_IDS, PotionLine};
use crate::menu::config_dir;
use crate::nametag::Nametag;
use crate::ui_style::UiStyle;
use crate::visual::Visual;

const MEMORY_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy)]
struct Timer {
    line: PotionLine,
    since: Instant,
}

pub struct Mods {
    pub config: ModConfig,
    pub policy: ServerPolicy,
    pub sprint: SprintToggle,
    pub sneak: SneakToggle,
    pub freelook: FreeLook,
    pub zoom: Zoom,
    pub left_clicks: ClickRate,
    pub right_clicks: ClickRate,
    pub combo: Combo,
    pub kills: KillTracker,
    pub stopwatch: Stopwatch,
    pub cooldowns: Cooldowns,
    pub memory: ProcessMemory,
    pub crosshair: Option<Crosshair>,
    pub visual: Visual,
    pub ui: UiStyle,
    pub chunk_borders: Option<ChunkBorders>,
    pub hitbox: Option<HitboxColors>,
    pub nametag: Option<Nametag>,
    pub tooltip_scroll: Option<u32>,
    path: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub struct ProcessMemory {
    sampled: Option<Instant>,
    bytes: Option<u64>,
}

impl ProcessMemory {
    pub fn bytes(&mut self, now: Instant) -> Option<u64> {
        let stale = self
            .sampled
            .is_none_or(|at| now.saturating_duration_since(at) >= MEMORY_INTERVAL);
        if stale {
            self.sampled = Some(now);
            self.bytes = debug_screen::process_memory();
        }
        self.bytes
    }
}

#[derive(Debug, Default)]
pub struct Potions {
    timers: Vec<Timer>,
    lines: Vec<PotionLine>,
}

pub fn mods_path(uuid: Option<&str>, name: &str) -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("mods").join(player_file(uuid, name)))
}

impl Mods {
    pub fn new(config: ModConfig, path: Option<PathBuf>) -> Self {
        let mut mods = Self {
            config,
            policy: ServerPolicy::default(),
            sprint: SprintToggle::default(),
            sneak: SneakToggle::default(),
            freelook: FreeLook::default(),
            zoom: Zoom::default(),
            left_clicks: ClickRate::default(),
            right_clicks: ClickRate::default(),
            combo: Combo::default(),
            kills: KillTracker::default(),
            stopwatch: Stopwatch::default(),
            cooldowns: Cooldowns::default(),
            memory: ProcessMemory::default(),
            crosshair: None,
            visual: Visual::default(),
            ui: UiStyle::default(),
            chunk_borders: None,
            hitbox: None,
            nametag: None,
            tooltip_scroll: None,
            path,
        };
        mods.sync();
        mods
    }

    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    pub fn paused() -> Self {
        Self::new(ModConfig::default(), None)
    }

    pub fn load(path: Option<PathBuf>) -> Self {
        let config = match path.as_deref().map(ModConfig::load) {
            Some(Ok(config)) => config,
            Some(Err(error)) => {
                log::warn!("{error}; using default mod settings");
                ModConfig::default()
            }
            None => ModConfig::default(),
        };
        Self::new(config, path)
    }

    pub fn active(&self, id: &str) -> bool {
        self.config.enabled(id) && self.policy.allows(id)
    }

    pub fn kill_sound(&self) -> Option<(&'static str, f32)> {
        if !self.active(mako_mods::KILL_SOUNDS) {
            return None;
        }
        let volume = match self.config.value(mako_mods::KILL_SOUNDS, "volume") {
            Some(mako_mods::SettingValue::Number(v)) if v.is_finite() => {
                (v / 100.0).clamp(0.0, 1.0)
            }
            _ => 0.8,
        };
        let sound = self.config.choice(mako_mods::KILL_SOUNDS, "sound");
        Some((mako_mods::kill_sound_event(sound), volume))
    }

    pub fn fly_boost(&self) -> f32 {
        mako_mods::fly_boost_multiplier(&self.config, self.policy.allows(mako_mods::FLY_BOOST))
    }

    pub fn nick(&self) -> Option<&str> {
        self.active(mako_mods::NICK_HIDER)
            .then(|| self.config.nick_text())
    }

    pub fn cosmetics_allowed(&self) -> bool {
        self.policy.allows(COSMETICS)
    }

    pub fn nick_hides_skin(&self) -> bool {
        self.active(mako_mods::NICK_HIDER) && self.config.flag(mako_mods::NICK_HIDER, "skin")
    }
    pub fn reason(&self, id: &str) -> Option<&str> {
        self.policy.reason(id)
    }

    pub fn toggle(&mut self, id: &str) -> bool {
        if self.reason(id).is_some() {
            return false;
        }
        let enabled = !self.config.enabled(id);
        self.config.set_enabled(id, enabled);
        self.changed();
        true
    }

    pub fn changed(&mut self) {
        self.sync();
        self.save();
    }

    pub fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Err(error) = self.config.save(path) {
            log::warn!("cannot save mod settings to {}: {error}", path.display());
        }
    }

    pub fn sync(&mut self) {
        self.sprint
            .set_enabled(self.active(mako_mods::TOGGLE_SPRINT));
        self.sneak.set_enabled(self.active(mako_mods::TOGGLE_SNEAK));
        if !self.active(mako_mods::FREELOOK) {
            self.freelook.end();
        }
        self.crosshair = self
            .active(mako_mods::CUSTOM_CROSSHAIR)
            .then(|| Crosshair::from_config(&self.config));
        self.zoom.configure(&self.config);
        if !self.active(mako_mods::ZOOM) {
            self.zoom.reset();
        }
        let visual = Visual::from_config(&self.config, |id| self.active(id));
        self.visual = visual;
        let ui = UiStyle::from_config(&self.config, |id| self.active(id));
        self.ui = ui;
        self.chunk_borders = self
            .active(mako_mods::CHUNK_BORDERS)
            .then(|| ChunkBorders::from_config(&self.config));
        self.hitbox = self
            .active(mako_mods::HITBOX)
            .then(|| HitboxColors::from_config(&self.config));
        self.nametag = self
            .active(mako_mods::NAMETAG)
            .then(|| Nametag::from_config(&self.config));
        self.tooltip_scroll = self.active(mako_mods::SCROLL_TOOLTIPS).then(|| {
            match self.config.value(mako_mods::SCROLL_TOOLTIPS, "lines") {
                Some(mako_mods::SettingValue::Number(lines)) if lines.is_finite() => {
                    lines.clamp(1.0, 5.0) as u32
                }
                _ => 1,
            }
        });
    }

    pub fn leave_server(&mut self) {
        self.policy.clear();
        self.left_clicks.clear();
        self.right_clicks.clear();
        self.combo.reset();
        self.kills.reset();
        self.cooldowns.reset();
        self.freelook.end();
        self.sneak.release();
        self.zoom.reset();
        self.sync();
    }

    pub fn cooldown_seconds(&self, cooldown: Cooldown, now: Instant) -> Option<u32> {
        let length = mako_mods::cooldown_length(&self.config, cooldown);
        self.cooldowns
            .remaining(cooldown, length, now)
            .map(|left| left.as_secs_f32().ceil() as u32)
    }

    pub fn receive(&mut self, channel: &str, data: &[u8]) -> Vec<ClientPacket> {
        let received = self.policy.receive(channel, data, mako_mods::control_ids());
        if let Some(error) = &received.error {
            log::warn!("ignoring {} message: {error}", control::CHANNEL);
        }
        if received.changed {
            log::info!("server mod rules changed");
            self.sync();
        }
        received
            .replies
            .into_iter()
            .map(|reply| {
                ClientPacket::PluginMessage(PluginMessage {
                    channel: reply.channel.to_string(),
                    data: reply.data,
                })
            })
            .collect()
    }
}

impl Potions {
    pub fn clear(&mut self) {
        self.timers.clear();
        self.lines.clear();
    }

    pub fn applied(&mut self, id: u8, amplifier: i8, ticks: i32, now: Instant) {
        let line = PotionLine {
            id,
            amplifier,
            ticks,
            sprite: None,
        };
        match self.timers.iter_mut().find(|t| t.line.id == id) {
            Some(timer) => *timer = Timer { line, since: now },
            None => self.timers.push(Timer { line, since: now }),
        }
    }

    pub fn update(&mut self, effects: &Effects, now: Instant) -> &[PotionLine] {
        self.timers.retain(|t| effects.get(t.line.id).is_some());
        self.lines.clear();
        for id in POTION_IDS {
            let Some(effect) = effects.get(id) else {
                continue;
            };
            let line = match self.timers.iter().find(|t| t.line.id == id) {
                Some(timer) if timer.line.ticks >= 32767 => timer.line,
                Some(timer) => {
                    let elapsed = now.saturating_duration_since(timer.since).as_secs_f64() * 20.0;
                    PotionLine {
                        ticks: (f64::from(timer.line.ticks) - elapsed).max(0.0) as i32,
                        ..timer.line
                    }
                }
                None => PotionLine {
                    id,
                    amplifier: effect.amplifier,
                    ticks: 0,
                    sprite: None,
                },
            };
            self.lines.push(line);
        }
        &self.lines
    }

    pub fn lines(&self) -> &[PotionLine] {
        &self.lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_mods::{BUILTIN, RECONNECT};

    #[test]
    fn server_rules_lock_mods_and_end_freelook() {
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::FREELOOK);
        mods.toggle(mako_mods::TOGGLE_SPRINT);
        assert!(mods.active(mako_mods::FREELOOK));
        assert!(mods.sprint.is_enabled());
        mods.freelook.begin(0.0, 0.0);
        mods.sprint.press();
        let replies = mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":[{"id":"freelook","reason":"No freelook."},"toggle_sprint"]}"#,
        );
        assert_eq!(replies.len(), 2);
        assert!(!mods.active(mako_mods::FREELOOK));
        assert!(!mods.freelook.is_active());
        assert!(!mods.sprint.is_enabled() && !mods.sprint.is_latched());
        assert!(mods.config.enabled(mako_mods::FREELOOK));
        assert!(!mods.toggle(mako_mods::FREELOOK));
        assert_eq!(mods.reason(mako_mods::FREELOOK), Some("No freelook."));
        mods.leave_server();
        assert!(mods.active(mako_mods::FREELOOK));
        assert!(mods.sprint.is_enabled());
    }

    #[test]
    fn toggle_sneak_follows_server_rules_and_releases() {
        let mut mods = Mods::new(ModConfig::default(), None);
        assert!(!mods.active(mako_mods::TOGGLE_SNEAK));
        assert!(mods.toggle(mako_mods::TOGGLE_SNEAK));
        assert!(mods.sneak.is_enabled());
        mods.sneak.press();
        assert!(mods.sneak.is_latched());

        let replies = mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["toggle_sneak"]}"#,
        );
        assert_eq!(replies.len(), 2);
        assert!(!mods.sneak.is_enabled() && !mods.sneak.is_latched());
        assert!(!mods.toggle(mako_mods::TOGGLE_SNEAK));

        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"allow","mods":["toggle_sneak"]}"#,
        );
        assert!(mods.sneak.is_enabled());
        mods.sneak.press();
        mods.leave_server();
        assert!(mods.sneak.is_enabled() && !mods.sneak.is_latched());
    }

    #[test]
    fn fly_boost_works_on_servers_until_the_server_disables_it() {
        let mut config = ModConfig::default();
        config.set_enabled(mako_mods::FLY_BOOST, true);
        assert!(config.set_value(
            mako_mods::FLY_BOOST,
            "multiplier",
            mako_mods::SettingValue::Number(3.0)
        ));
        let mut mods = Mods::new(config, None);
        assert_eq!(mods.fly_boost(), 3.0);
        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":[{"id":"fly_boost","reason":"No."}]}"#,
        );
        assert_eq!(mods.fly_boost(), 1.0);
        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"allow","mods":["fly_boost"]}"#,
        );
        assert_eq!(mods.fly_boost(), 3.0);
        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":[{"id":"*","reason":"Off."}]}"#,
        );
        assert_eq!(mods.fly_boost(), 1.0);
        mods.leave_server();
        assert_eq!(mods.fly_boost(), 3.0);
    }

    #[test]
    fn server_can_disable_new_hud_mods() {
        let mut mods = Mods::new(ModConfig::default(), None);
        let ids = [
            mako_mods::PING,
            mako_mods::DIRECTION,
            mako_mods::ITEM_COUNTER,
            mako_mods::PLAYTIME,
            mako_mods::DAY_COUNTER,
            mako_mods::STOPWATCH,
            mako_mods::COMBO,
            mako_mods::CLOCK,
            mako_mods::SERVER_ADDRESS,
            mako_mods::MEMORY,
            mako_mods::HEALTH_INDICATOR,
            mako_mods::TNT_COUNTDOWN,
            mako_mods::ENVIRONMENT,
            mako_mods::BLOCK_INFO,
            mako_mods::CHUNK_BORDERS,
            mako_mods::HITBOX,
            mako_mods::ACTION_BAR,
            mako_mods::NAMETAG,
            mako_mods::ITEMS_2D,
            mako_mods::ITEM_PHYSICS,
            mako_mods::KILL_SOUNDS,
            mako_mods::SCROLL_TOOLTIPS,
            mako_mods::GLINT_COLOR,
            mako_mods::PARTICLE_CHANGER,
            mako_mods::MENU_BLUR,
        ];
        for id in ids {
            assert!(!mods.active(id));
            mods.toggle(id);
            assert!(mods.active(id));
        }
        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["ping","direction","item_counter","playtime","day_counter","stopwatch","combo_counter","clock","server_address","memory","health_indicator","tnt_countdown","environment","block_info","chunk_borders","hitbox","nametag","items_2d","item_physics","action_bar","kill_sounds","scroll_tooltips","glint_color","particle_changer","menu_blur"]}"#,
        );
        assert!(ids.iter().all(|id| !mods.active(id)));
        assert_eq!(mods.chunk_borders, None);
        assert_eq!(mods.hitbox, None);
        assert_eq!(mods.nametag, None);
        assert_eq!(mods.tooltip_scroll, None);
        mods.leave_server();
        assert!(ids.iter().all(|id| mods.active(id)));
    }

    #[test]
    fn server_can_disable_every_registered_feature() {
        let mut config = ModConfig::default();
        for info in mako_mods::BUILTIN {
            assert!(!config.enabled(info.id), "{} is on by default", info.id);
            config.set_enabled(info.id, true);
        }
        let mut mods = Mods::new(config, None);
        for id in mako_mods::control_ids() {
            let message = format!(r#"{{"v":1,"type":"disable","mods":["{id}"]}}"#);
            mods.receive(control::CHANNEL, message.as_bytes());
            assert!(!mods.active(id), "{id} cannot be disabled");
            assert!(mods.reason(id).is_some(), "{id} shows no lock");
            mods.leave_server();
        }
        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["*"]}"#,
        );
        assert!(mako_mods::control_ids().all(|id| !mods.active(id)));
        mods.leave_server();
        assert!(mako_mods::BUILTIN.iter().all(|m| mods.active(m.id)));
    }

    #[test]
    fn server_lock_and_disconnect_reset_zoom_immediately() {
        let mut config = ModConfig::default();
        assert!(config.set_value(
            mako_mods::ZOOM,
            "fov_percent",
            mako_mods::SettingValue::Number(25.0),
        ));
        let mut mods = Mods::new(config, None);
        assert!(!mods.active(mako_mods::ZOOM));
        assert!(mods.toggle(mako_mods::ZOOM));
        mods.zoom.set_held(true);
        assert_eq!(mods.zoom.apply_fov(1.0, 0.5), 0.25);
        assert!(mods.zoom.scroll(1.0));
        assert!(mods.zoom.apply_fov(1.0, 0.5) < 0.25);

        let replies = mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["zoom"]}"#,
        );
        assert_eq!(replies.len(), 2);
        assert!(mods.config.enabled(mako_mods::ZOOM));
        assert!(!mods.active(mako_mods::ZOOM));
        assert!(!mods.toggle(mako_mods::ZOOM));
        assert_eq!(mods.zoom.apply_fov(1.0, 0.0), 1.0);
        assert!(!mods.zoom.scroll(1.0));

        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"allow","mods":["zoom"]}"#,
        );
        assert!(mods.active(mako_mods::ZOOM));
        assert_eq!(mods.zoom.apply_fov(1.0, 0.05), 1.0);

        mods.zoom.set_held(true);
        assert_eq!(mods.zoom.apply_fov(1.0, 0.5), 0.25);
        assert!(mods.zoom.scroll(1.0));
        assert!(mods.zoom.apply_fov(1.0, 0.5) < 0.25);
        mods.leave_server();
        assert!(mods.active(mako_mods::ZOOM));
        assert_eq!(mods.zoom.apply_fov(1.0, 0.0), 1.0);
        mods.zoom.set_held(true);
        assert_eq!(mods.zoom.apply_fov(1.0, 0.5), 0.25);
    }

    #[test]
    fn cooldown_timers_end_when_leaving_the_server() {
        let mut config = ModConfig::default();
        assert!(config.set_value(
            mako_mods::COOLDOWNS,
            "pearl_seconds",
            mako_mods::SettingValue::Number(20.0),
        ));
        let mut mods = Mods::new(config, None);
        let start = Instant::now();
        mods.cooldowns.use_item(mako_mods::ENDER_PEARL, start);
        assert_eq!(mods.cooldown_seconds(Cooldown::EnderPearl, start), Some(20));
        assert_eq!(
            mods.cooldown_seconds(Cooldown::EnderPearl, start + Duration::from_millis(1500)),
            Some(19)
        );
        assert_eq!(mods.cooldown_seconds(Cooldown::GoldenApple, start), None);
        mods.leave_server();
        assert_eq!(mods.cooldown_seconds(Cooldown::EnderPearl, start), None);
    }

    #[test]
    fn vanilla_servers_get_no_extra_packets() {
        let mut mods = Mods::new(ModConfig::default(), None);
        assert!(mods.receive("MC|Brand", b"\x06Spigot").is_empty());
        assert!(mods.receive("REGISTER", b"BungeeCord").is_empty());
        assert!(mods.receive("BungeeCord", b"").is_empty());
    }

    #[test]
    fn crosshair_follows_server_rules_and_restores_user_settings() {
        let mut mods = Mods::new(ModConfig::default(), None);
        assert!(mods.crosshair.is_none());
        assert!(mods.toggle(mako_mods::CUSTOM_CROSSHAIR));
        let chosen = mods.crosshair;
        assert!(chosen.is_some());

        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["custom_crosshair"]}"#,
        );
        assert!(mods.crosshair.is_none());
        assert!(!mods.toggle(mako_mods::CUSTOM_CROSSHAIR));
        mods.leave_server();
        assert_eq!(mods.crosshair, chosen);
    }

    #[test]
    fn visual_mods_fall_back_to_vanilla_when_the_server_locks_them() {
        let mut mods = Mods::new(ModConfig::default(), None);
        assert_eq!(mods.visual, Visual::default());
        for id in [
            mako_mods::HURT_CAM,
            mako_mods::BLOCK_OUTLINE,
            mako_mods::FOV_CHANGER,
            mako_mods::HIT_COLOUR,
        ] {
            assert!(mods.toggle(id));
        }
        assert!(mods.config.set_value(
            mako_mods::HURT_CAM,
            "strength",
            mako_mods::SettingValue::Number(0.0),
        ));
        mods.sync();
        assert_eq!(mods.visual.hurt_scale, 0.0);
        assert!(mods.visual.no_sprint_fov && mods.visual.no_effects_fov);
        assert_ne!(mods.visual, Visual::default());

        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["hurt_cam","block_outline","fov_changer","hit_colour"]}"#,
        );
        assert_eq!(mods.visual, Visual::default());
        mods.leave_server();
        assert_ne!(mods.visual, Visual::default());
        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":[{"id":"*","reason":"Locked."}]}"#,
        );
        assert_eq!(mods.visual, Visual::default());
    }

    #[test]
    fn potion_timers_count_down_and_follow_the_effects() {
        let mut potions = Potions::default();
        let mut effects = Effects::default();
        let start = Instant::now();
        effects.apply(mako_world::Effect {
            id: 1,
            amplifier: 1,
            duration: 200,
        });
        potions.applied(1, 1, 200, start);
        let later = start + std::time::Duration::from_secs(2);
        let lines = potions.update(&effects, later).to_vec();
        assert_eq!(lines.len(), 1);
        assert!((158..=160).contains(&lines[0].ticks), "{}", lines[0].ticks);
        effects.remove(1);
        assert!(potions.update(&effects, later).is_empty());
    }

    #[test]
    fn every_builtin_and_special_feature_can_be_disabled_via_id_and_wildcard() {
        let mut config = ModConfig::default();
        for info in BUILTIN {
            assert!(!config.enabled(info.id), "{} should default off", info.id);
            config.set_enabled(info.id, true);
        }
        let mut mods = Mods::new(config, None);
        let replies = mods.receive(control::REGISTER, control::CHANNEL.as_bytes());
        assert_eq!(replies.len(), 2);
        let ClientPacket::PluginMessage(hello) = &replies[1] else {
            panic!("expected hello plugin message");
        };
        let hello_json: serde_json::Value = serde_json::from_slice(&hello.data).unwrap();
        let listed = hello_json["mods"].as_array().unwrap();
        for info in BUILTIN {
            assert!(listed.iter().any(|v| v == info.id), "missing {}", info.id);
        }
        assert!(listed.iter().any(|v| v == RECONNECT));
        assert!(listed.iter().any(|v| v == COSMETICS));

        for info in BUILTIN {
            let msg = format!(r#"{{"v":1,"type":"disable","mods":["{}"]}}"#, info.id);
            mods.receive(control::CHANNEL, msg.as_bytes());
            assert!(!mods.active(info.id), "{} stayed active", info.id);
            assert!(mods.reason(info.id).is_some(), "{} had no reason", info.id);
            mods.leave_server();
            assert!(mods.active(info.id), "{} was not restored", info.id);
        }

        mods.receive(
            control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":[{"id":"*","reason":"Lock all"}]}"#,
        );
        for info in BUILTIN {
            assert!(!mods.active(info.id), "{} active under *", info.id);
            assert_eq!(mods.reason(info.id), Some("Lock all"));
        }
        assert!(!mods.cosmetics_allowed());
        assert_eq!(mods.reason(RECONNECT), Some("Lock all"));
        assert_eq!(mods.fly_boost(), 1.0);
        assert_eq!(mods.visual, Visual::default());
        assert!(mods.crosshair.is_none());

        mods.leave_server();
        for info in BUILTIN {
            assert!(mods.active(info.id), "{} not restored on leave", info.id);
            assert_eq!(mods.reason(info.id), None);
        }
        assert!(mods.cosmetics_allowed());
        assert_eq!(mods.reason(RECONNECT), None);
    }
}
