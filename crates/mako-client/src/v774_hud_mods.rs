//! Mako's HUD mods (keystrokes, CPS, FPS, coordinates and the other text
//! widgets) in the 1.21.11 client.
//!
//! The widgets, their settings and their saved positions are the ones the
//! 1.8.9 client uses (`hud_mods`, `mods.json`), so a layout made in one version
//! shows the same in the other. Widgets that read 1.8.9 items or the 1.8.9
//! server HUD (armour, potions, item counter, block info, inventory, paper
//! doll, the server's boss bar and sidebar) stay off here until they read
//! 1.21.11 data; 1.21.11 draws its own boss bars and sidebar.

use std::time::{Duration, Instant};

use mako_assets::{GuiAtlas, Image, ItemModels};
use mako_protocol::play::ClientPacket;
use mako_protocol::v774::play::serverbound::PluginMessage;
use mako_render::Ui;
use mako_world::Inventory;

use crate::chat::Translations;
use crate::font::BitmapFont;
use crate::hud_mods::{self, HudFrame, Keys, PotionLine, SprintState};
use crate::items::ItemIcons;
use crate::mods::Mods;
use crate::v774_hud::{effect_icon, effect_src};
use crate::v774_player::ActiveEffect;
use crate::widgets::Rect;

/// The widgets that work from 1.21.11 data.
pub const SUPPORTED: [&str; 15] = [
    mako_mods::KEYSTROKES,
    mako_mods::CPS,
    mako_mods::FPS,
    mako_mods::PING,
    mako_mods::DIRECTION,
    mako_mods::COORDINATES,
    mako_mods::COMPASS,
    mako_mods::TOGGLE_SPRINT,
    mako_mods::TOGGLE_SNEAK,
    mako_mods::PLAYTIME,
    mako_mods::CLOCK,
    mako_mods::SERVER_ADDRESS,
    mako_mods::MEMORY,
    mako_mods::SPEEDOMETER,
    mako_mods::POTION_STATUS,
];

/// The effects the potion widget can name, in 1.8.9 id order (Minecraft
/// Wiki, Status effect: Java Edition IDs). Newer effects are left out until
/// the widget has 1.21.11 names.
const LEGACY_EFFECTS: [&str; 23] = [
    "speed",
    "slowness",
    "haste",
    "mining_fatigue",
    "strength",
    "instant_health",
    "instant_damage",
    "jump_boost",
    "nausea",
    "regeneration",
    "resistance",
    "fire_resistance",
    "water_breathing",
    "invisibility",
    "blindness",
    "night_vision",
    "hunger",
    "weakness",
    "poison",
    "wither",
    "health_boost",
    "absorption",
    "saturation",
];
const ENDLESS_TICKS: i32 = 32767;

/// The potion widget's lines from the player's effects, with the 1.21.11
/// effect icons.
pub fn potion_lines<'a>(
    effects: impl Iterator<Item = (&'a str, ActiveEffect)>,
    out: &mut Vec<PotionLine>,
) {
    out.clear();
    for (name, effect) in effects {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        let Some(index) = LEGACY_EFFECTS.iter().position(|known| *known == short) else {
            continue;
        };
        let sprite = effect_icon(short).map(|(icon, _)| effect_src(icon));
        out.push(PotionLine {
            id: index as u8 + 1,
            amplifier: effect.amplifier.clamp(0, i32::from(i8::MAX)) as i8,
            ticks: if effect.duration < 0 {
                ENDLESS_TICKS
            } else {
                effect.duration.min(ENDLESS_TICKS)
            },
            sprite,
        });
    }
}

const MODERN_REGISTER: &str = "minecraft:register";

pub fn supported(id: &str) -> bool {
    SUPPORTED.contains(&id)
}

/// What the game knows this frame, in the widgets' terms.
#[derive(Debug, Clone, Copy)]
pub struct ModInput<'a> {
    pub fps: u32,
    pub ping: Option<i32>,
    pub server: Option<&'a str>,
    pub keys: Keys,
    pub position: Option<(f64, f64, f64)>,
    pub yaw: f32,
    pub sprint: SprintState,
    pub sneak_toggled: bool,
    /// Blocks per second: horizontal, vertical.
    pub speed: Option<(f32, f32)>,
    pub saturation: Option<f32>,
}

pub struct ModHud {
    pub mods: Mods,
    font: BitmapFont,
    items: ItemIcons,
    inventory: Inventory,
    lang: Translations,
    layout: Vec<(&'static str, Rect, f32)>,
    started: Instant,
    attack_held: bool,
    use_held: bool,
    potions: Vec<PotionLine>,
}

fn empty_items() -> ItemIcons {
    let atlas = GuiAtlas {
        image: Image {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        },
        icons: Default::default(),
        grass: 0,
        foliage: 0,
    };
    ItemIcons::new(ItemModels::default(), &atlas)
}

impl ModHud {
    pub fn new(mods: Mods, now: Instant) -> Self {
        Self {
            mods,
            // Unloaded: text falls back to the UI font the 1.21.11 HUD uses.
            font: BitmapFont::from_atlas(&[]),
            items: empty_items(),
            inventory: Inventory::default(),
            lang: Translations::default(),
            layout: Vec::with_capacity(SUPPORTED.len()),
            started: now,
            attack_held: false,
            use_held: false,
            potions: Vec::new(),
        }
    }

    pub fn attack(&mut self, pressed: bool, now: Instant) {
        if pressed && !self.attack_held {
            self.mods.left_clicks.click(now);
        }
        self.attack_held = pressed;
    }

    pub fn use_item(&mut self, pressed: bool, now: Instant) {
        if pressed && !self.use_held {
            self.mods.right_clicks.click(now);
        }
        self.use_held = pressed;
    }

    /// Focus lost or a screen opened: keys stop showing as held.
    pub fn release(&mut self) {
        self.attack_held = false;
        self.use_held = false;
    }

    pub fn held(&self) -> (bool, bool) {
        (self.attack_held, self.use_held)
    }

    /// A plugin message from the server. Mako's control channel
    /// (`mako:control`) can turn mods off on this server; the answers to send
    /// back come out. 1.13+ names Bukkit's `REGISTER` `minecraft:register`.
    pub fn plugin_message(&mut self, channel: &str, data: &[u8]) -> Vec<PluginMessage> {
        let channel = if channel == MODERN_REGISTER {
            mako_mods::control::REGISTER
        } else {
            channel
        };
        if channel != mako_mods::control::REGISTER && channel != mako_mods::control::CHANNEL {
            return Vec::new();
        }
        self.mods
            .receive(channel, data)
            .into_iter()
            .filter_map(|packet| match packet {
                ClientPacket::PluginMessage(message) => Some(PluginMessage {
                    channel: if message.channel == mako_mods::control::REGISTER {
                        MODERN_REGISTER.to_string()
                    } else {
                        message.channel
                    },
                    data: message.data,
                }),
                _ => None,
            })
            .collect()
    }

    /// A new server behind a proxy, or the connection closed: its rules end.
    pub fn leave_server(&mut self) {
        self.mods.leave_server();
        self.release();
    }

    /// Refreshes the potion widget's lines when it is on.
    pub fn update_potions<'a>(&mut self, effects: impl Iterator<Item = (&'a str, ActiveEffect)>) {
        if self.mods.active(mako_mods::POTION_STATUS) {
            potion_lines(effects, &mut self.potions);
        } else {
            self.potions.clear();
        }
    }

    pub fn wants_ping(&self) -> bool {
        self.mods.active(mako_mods::PING)
    }

    pub fn draw(&mut self, ui: &mut Ui, input: &ModInput<'_>, now: Instant) {
        let memory = if self.mods.active(mako_mods::MEMORY) {
            self.mods.memory.bytes(now)
        } else {
            None
        };
        let cps = (
            self.mods.left_clicks.rate(now),
            self.mods.right_clicks.rate(now),
        );
        let frame = HudFrame {
            font: &self.font,
            items: &self.items,
            inventory: &self.inventory,
            lang: &self.lang,
            server_ui: None,
            fps: input.fps,
            ping: input.ping,
            item_count: None,
            playtime: now.saturating_duration_since(self.started).as_secs(),
            day: None,
            stopwatch: Duration::ZERO,
            combo: 0,
            ender_pearl: None,
            golden_apple: None,
            server: input.server,
            server_icon: None,
            memory,
            cps,
            keys: input.keys,
            position: input.position,
            yaw: input.yaw,
            sprint: input.sprint,
            sneak_toggled: input.sneak_toggled,
            potions: &self.potions,
            block: None,
            packs: &[],
            server_pack: None,
            speed: input.speed,
            saturation: input.saturation,
            action_bar: None,
            doll: false,
            sample: false,
        };
        let mods = &self.mods;
        hud_mods::draw_all(
            ui,
            &mods.config,
            |id| supported(id) && mods.active(id),
            &frame,
            &mut self.layout,
        );
    }
}

/// The sprint line of the Toggle Sprint widget.
pub fn sprint_state(toggled: bool, sprinting: bool, sneaking: bool) -> SprintState {
    if toggled {
        SprintState::Toggled
    } else if sprinting {
        SprintState::Sprinting
    } else if sneaking {
        SprintState::Sneaking
    } else {
        SprintState::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_and_server_widgets_stay_off() {
        for id in [
            mako_mods::ARMOR_STATUS,
            mako_mods::ITEM_COUNTER,
            mako_mods::BLOCK_INFO,
            mako_mods::INVENTORY_HUD,
            mako_mods::PAPER_DOLL,
            mako_mods::BOSS_BAR,
            mako_mods::SCOREBOARD,
            mako_mods::ACTION_BAR,
        ] {
            assert!(!supported(id), "{id}");
        }
        assert!(supported(mako_mods::KEYSTROKES));
        assert!(supported(mako_mods::CPS));
    }

    #[test]
    fn every_supported_widget_is_a_movable_hud_mod() {
        let ids: Vec<&str> = hud_mods::hud_ids().collect();
        for id in SUPPORTED {
            assert!(ids.contains(&id), "{id}");
        }
    }

    #[test]
    fn clicks_count_once_per_press() {
        let mut hud = ModHud::new(Mods::paused(), Instant::now());
        let now = Instant::now();
        hud.attack(true, now);
        hud.attack(true, now);
        hud.attack(false, now);
        hud.attack(true, now);
        hud.use_item(true, now);
        assert_eq!(hud.mods.left_clicks.rate(now), 2);
        assert_eq!(hud.mods.right_clicks.rate(now), 1);
        assert_eq!(hud.held(), (true, true));
        hud.release();
        assert_eq!(hud.held(), (false, false));
    }

    #[test]
    fn the_control_channel_works_with_modern_channel_names() {
        let mut hud = ModHud::new(Mods::paused(), Instant::now());
        assert!(hud.plugin_message("minecraft:brand", b"paper").is_empty());
        let replies = hud.plugin_message("minecraft:register", b"WECUI\0mako:control");
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0].channel, "minecraft:register");
        assert_eq!(replies[1].channel, "mako:control");
        hud.plugin_message(
            "mako:control",
            br#"{"v":1,"type":"disable","mods":["cps"]}"#,
        );
        assert!(!hud.mods.active(mako_mods::CPS));
        assert!(hud.mods.reason(mako_mods::CPS).is_some());
        hud.leave_server();
        assert!(hud.mods.reason(mako_mods::CPS).is_none());
    }

    #[test]
    fn effects_become_widget_lines_with_their_1_21_11_icons() {
        let effect = |amplifier, duration| ActiveEffect {
            amplifier,
            duration,
            ambient: false,
            show_icon: true,
        };
        let mut lines = Vec::new();
        potion_lines(
            [
                ("minecraft:speed", effect(1, 600)),
                ("minecraft:slow_falling", effect(0, 600)),
                ("minecraft:fire_resistance", effect(0, -1)),
            ]
            .into_iter(),
            &mut lines,
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(
            (lines[0].id, lines[0].amplifier, lines[0].ticks),
            (1, 1, 600)
        );
        assert_eq!(lines[1].id, 12);
        assert_eq!(lines[1].ticks, ENDLESS_TICKS);
        assert!(lines.iter().all(|line| line.sprite.is_some()));
    }

    #[test]
    fn toggled_sprint_shows_before_vanilla_sprint() {
        assert_eq!(sprint_state(true, true, false), SprintState::Toggled);
        assert_eq!(sprint_state(false, true, false), SprintState::Sprinting);
        assert_eq!(sprint_state(false, false, true), SprintState::Sneaking);
        assert_eq!(sprint_state(false, false, false), SprintState::Idle);
    }
}
