use std::f32::consts::TAU;
use std::sync::OnceLock;
use std::time::Instant;

use glam::Vec3;
use mako_mods::{HEALTH_INDICATOR, SettingValue};
use mako_render::custom_sky::{self, BuiltinSky};
use mako_render::hearts::HeartColor;
use mako_render::objects::{tnt_flash, tnt_swell};
use mako_render::{
    ARMOUR_SLOTS, Cape, CapeSwing, Color, EntityMesh, FloatingCape, HealthLabel, MobInstance,
    MobKind, MobLook, PlayerInstance, PlayerPose, Ui, rgb, rgba,
};
use mako_world::{Enchantment, ItemStack, SKIN_PARTS_ALL};

use crate::border_view;
use crate::cosmetics::CapeChoice;
use crate::font::BitmapFont;
use crate::health_tag;
use crate::hud_mods::HudFrame;
use crate::mods::Mods;
use crate::skins::Look;

const SKIN: u32 = 0xb4845f;
const HAIR: u32 = 0x3b2a1a;
const SHIRT: u32 = 0x00a8a8;
const PANTS: u32 = 0x3c3ca8;
const DIRT: u32 = 0x866043;
const GRASS: u32 = 0x5d9c3a;
const STONE: u32 = 0x7d7d7d;
const ORE: u32 = 0x5decf5;
const SKY: u32 = 0x8fb6ff;
const LABEL: u32 = 0xa0a0a0;
const NIGHT: u32 = 0x0b1030;
const DUSK: u32 = 0xe8763a;
const FOG: u32 = 0xc8d0dc;
const PANEL: u32 = 0x2b3a4a;
const WHITE: u32 = 0xffffff;
const PRESET_TICKS: [f32; 4] = [1000.0, 6000.0, 11_500.0, 18_000.0];
const TIME_NAMES: [&str; 6] = ["Server", "Morning", "Noon", "Sunset", "Night", "Custom"];
const WEATHER_NAMES: [&str; 4] = ["Server", "Clear", "Rain", "Thunder"];
const SKY_W: usize = 96;
const SKY_ROWS: usize = 46;
const SKY_HORIZON: f32 = 40.0;
const SKY_TOP_DEGREES: f32 = 48.0;
const SKY_PANORAMA: usize = 346;
const SKY_TURN_SECONDS: f32 = 90.0;
const SKY_NAMES: [&str; 4] = ["Nebula", "Sunset", "Clean", "Resource pack"];
const SKY_STARS: [(f32, f32); 14] = [
    (8.0, 6.0),
    (19.0, 15.0),
    (27.0, 4.0),
    (36.0, 21.0),
    (41.0, 9.0),
    (53.0, 3.0),
    (58.0, 17.0),
    (66.0, 26.0),
    (79.0, 5.0),
    (84.0, 19.0),
    (90.0, 11.0),
    (13.0, 27.0),
    (47.0, 29.0),
    (73.0, 13.0),
];
const FLAME: u32 = 0xe8761a;
const FLAME_CORE: u32 = 0xf6c744;
const FLAME_HEIGHTS: [f32; 12] = [
    22.0, 28.0, 18.0, 30.0, 24.0, 32.0, 20.0, 28.0, 22.0, 30.0, 18.0, 26.0,
];
const TAG_BACK: f32 = 0.25;
const TAG_H: f32 = 10.0;
const HURT_TILT_DEGREES: f32 = 14.0;
const DIAMOND_SWORD: u16 = 276;
const BOW: u16 = 261;
const TNT_BLOCK: u16 = 46;
const SKULL: u16 = 397;
const PORKCHOP: u16 = 319;
const DIAMOND: u16 = 264;
const PLAYER_UNITS: f32 = 2.0;

pub fn size(id: &str) -> Option<(f32, f32)> {
    Some(match id {
        mako_mods::HIT_COLOUR => (90.0, 48.0),
        mako_mods::NICK_HIDER => (90.0, 50.0),
        mako_mods::BLOCK_OUTLINE => (104.0, 44.0),
        mako_mods::HURT_CAM => (96.0, 60.0),
        mako_mods::MOTION_BLUR => (110.0, 36.0),
        mako_mods::FULLBRIGHT => (116.0, 46.0),
        mako_mods::GLINT_COLOR => (40.0, 18.0),
        mako_mods::TNT_COUNTDOWN => (90.0, 48.0),
        mako_mods::LOW_FIRE => (116.0, 46.0),
        mako_mods::LOW_HEALTH => (112.0, 64.0),
        mako_mods::CHUNK_BORDERS => (104.0, 44.0),
        mako_mods::HITBOX => (96.0, 44.0),
        mako_mods::FOV_CHANGER => (112.0, 54.0),
        mako_mods::ENVIRONMENT => (116.0, 54.0),
        mako_mods::CUSTOM_SKY => (96.0, 70.0),
        mako_mods::NAMETAG => (96.0, 64.0),
        mako_mods::TITLES => (128.0, 80.0),
        mako_mods::BOSS_BAR => (140.0, 76.0),
        mako_mods::CHAT => (140.0, 64.0),
        mako_mods::WAYPOINTS => (140.0, 70.0),
        mako_mods::PARTICLE_CHANGER => (100.0, 50.0),
        mako_mods::TAB_LIST => (140.0, 76.0),
        _ => return None,
    })
}

pub fn paint(ui: &mut Ui, id: &str, mods: &Mods, frame: &HudFrame, (ox, oy): (f32, f32)) {
    let mut p = Painter { ui, ox, oy, frame };
    match id {
        mako_mods::HIT_COLOUR => hit_colour(&mut p, mods),
        mako_mods::NICK_HIDER => nick(&mut p, mods),
        mako_mods::BLOCK_OUTLINE => outline(&mut p, mods),
        mako_mods::HURT_CAM => hurt_cam(&mut p, mods),
        mako_mods::MOTION_BLUR => motion_blur(&mut p, mods),
        mako_mods::FULLBRIGHT => fullbright(&mut p, mods),
        mako_mods::GLINT_COLOR => glint(&mut p, mods),
        mako_mods::TNT_COUNTDOWN => tnt(&mut p),
        mako_mods::LOW_FIRE => low_fire(&mut p, mods),
        mako_mods::LOW_HEALTH => low_health(&mut p, mods),
        mako_mods::CHUNK_BORDERS => chunk_borders(&mut p, mods),
        mako_mods::HITBOX => hitbox(&mut p, mods),
        mako_mods::FOV_CHANGER => fov_changer(&mut p, mods),
        mako_mods::ENVIRONMENT => environment(&mut p, mods),
        mako_mods::CUSTOM_SKY => custom_sky_scene(&mut p, mods),
        mako_mods::NAMETAG => nametag(&mut p, mods),
        mako_mods::TITLES => titles(&mut p, mods),
        mako_mods::BOSS_BAR => boss_bar(&mut p, mods),
        mako_mods::CHAT => chat(&mut p, mods),
        mako_mods::WAYPOINTS => waypoints(&mut p, mods),
        mako_mods::PARTICLE_CHANGER => particles(&mut p, mods),
        mako_mods::TAB_LIST => tab_list(&mut p, mods),
        _ => {}
    }
}

struct Painter<'u, 'f> {
    ui: &'u mut Ui,
    ox: f32,
    oy: f32,
    frame: &'f HudFrame<'f>,
}

impl Painter<'_, '_> {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.ui.rect(self.ox + x, self.oy + y, w, h, color, 0.0);
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        let at = |(x, y): (f32, f32)| (self.ox + x, self.oy + y);
        self.ui.line(at(from), at(to), width, color);
    }

    fn label(&mut self, cx: f32, y: f32, text: &str) {
        let w = self.frame.font.width(text);
        let x = (self.ox + cx - w / 2.0).round();
        self.frame
            .font
            .draw(self.ui, x, self.oy + y, text, rgb(LABEL));
    }

    fn round(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color, radius: f32) {
        self.ui.rect(self.ox + x, self.oy + y, w, h, color, radius);
    }

    fn icon(&mut self, x: f32, y: f32, k: f32, stack: &ItemStack) {
        let items = self.frame.items;
        let base = self.ui.scale();
        self.ui.set_scale(base * k);
        items.draw(self.ui, (self.ox + x) / k, (self.oy + y) / k, stack);
        self.ui.set_scale(base);
    }

    fn text(&mut self, cx: f32, y: f32, text: &str, color: Color, scale: f32, shadow: bool) {
        let font = self.frame.font;
        let x = (self.ox + cx - font.width(text) * scale / 2.0).round();
        font.draw_scaled(self.ui, (x, self.oy + y), text, color, scale, shadow);
    }

    fn text_at(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        color: Color,
        scale: f32,
        shadow: bool,
    ) -> f32 {
        let font = self.frame.font;
        font.draw_scaled(
            self.ui,
            ((self.ox + x).round(), self.oy + y),
            text,
            color,
            scale,
            shadow,
        )
    }

    fn width(&self, text: &str) -> f32 {
        self.frame.font.width(text)
    }

    fn tag(&mut self, cx: f32, y: f32, spans: &[(String, u32)]) {
        let font = self.frame.font;
        let w: f32 = spans.iter().map(|(text, _)| font.width(text)).sum::<f32>() - 1.0;
        let x = (cx - w / 2.0).round();
        self.rect(x - 1.0, y, w + 2.0, TAG_H - 1.0, rgba(0, TAG_BACK));
        let mut pen = self.ox + x;
        for (text, color) in spans {
            pen += font.draw_flat(self.ui, pen, self.oy + y + 1.0, text, rgb(*color));
        }
    }

    fn figure(&mut self, cx: f32, top: f32, skin: u32, hair: Option<u32>, tint: Option<Color>) {
        let x = cx - 4.0;
        let parts = [
            (x, top, 8.0, 8.0, skin),
            (x, top + 8.0, 8.0, 12.0, SHIRT),
            (x - 4.0, top + 8.0, 4.0, 12.0, skin),
            (x + 8.0, top + 8.0, 4.0, 12.0, skin),
            (x, top + 20.0, 8.0, 12.0, PANTS),
        ];
        for (px, py, w, h, color) in parts {
            self.rect(px, py, w, h, rgb(color));
        }
        if let Some(hair) = hair {
            self.rect(x, top, 8.0, 2.0, rgb(hair));
        }
        if let Some(tint) = tint {
            for (px, py, w, h, _) in parts {
                self.rect(px, py, w, h, tint);
            }
        }
    }

    fn block(&mut self, x: f32, y: f32, side: f32, top: Option<u32>, body: u32) {
        self.rect(x, y, side, side, rgb(body));
        if let Some(top) = top {
            self.rect(x, y, side, side / 5.0, rgb(top));
        }
    }
}

fn number(mods: &Mods, id: &str, key: &str, fallback: f32) -> f32 {
    match mods.config.value(id, key) {
        Some(SettingValue::Number(value)) if value.is_finite() => value,
        _ => fallback,
    }
}

fn packed(rgba_value: u32) -> Color {
    rgba(rgba_value >> 8, (rgba_value & 0xff) as f32 / 255.0)
}

#[derive(Debug, Clone, Copy)]
pub struct HealthPreview {
    origin: (f32, f32),
    scale: f32,
    mouse: (f32, f32),
}

impl HealthPreview {
    pub const SIZE: (f32, f32) = (176.0, 76.0);

    pub fn new(ui: &Ui, (x, y): (f32, f32), mouse: (f32, f32), gui_scale: f32) -> Self {
        let scale = ui.scale();
        Self {
            origin: (x * scale / gui_scale, y * scale / gui_scale),
            scale: scale / gui_scale,
            mouse: (mouse.0 / scale - x, mouse.1 / scale - y),
        }
    }

    pub fn draw(
        self,
        mesh: &mut EntityMesh,
        font: &BitmapFont,
        mods: &Mods,
        look: &Look,
        textured: bool,
    ) {
        let player = PlayerInstance {
            position: Vec3::ZERO,
            body_yaw: 0.0,
            pose: PlayerPose::default(),
            model: look.model,
            textured,
            hurt: false,
            death: 0.0,
            skin: look.skin,
            cape: None,
            layers: SKIN_PARTS_ALL,
            local: true,
            armour: [None; ARMOUR_SLOTS],
        };
        let mob = MobInstance::new(MobKind::Zombie, MobLook::default(), Vec3::ZERO);
        let at = |x, y| {
            (
                self.origin.0 + x * self.scale,
                self.origin.1 + y * self.scale,
            )
        };
        let mouse = |x: f32| {
            (
                (x - self.mouse.0).clamp(-55.0, 55.0),
                (36.0 - self.mouse.1).clamp(-45.0, 45.0),
            )
        };
        let (left, right) = (45.0, 131.0);
        let model_scale = self.scale * 25.0;
        mesh.inventory_player(&player, at(left, 72.0), mouse(left), model_scale);
        mesh.inventory_mob(&mob, at(right, 72.0), mouse(right), model_scale);
        let style = health_tag::Style::read(&mods.config);
        let players = mods.config.flag(HEALTH_INDICATOR, "players");
        let name = if look.skin.is_some() {
            "Player"
        } else {
            "Steve"
        };
        mesh.gui_health_label(
            at(left, if players { 2.0 } else { 14.0 }),
            self.scale,
            HealthLabel::Text {
                width: font.width(name),
                glyphs: font.glyph_positions(name),
            },
            [1.0; 4],
        );
        for (x, health, shown) in [
            (left, 17.0, players),
            (right, 7.0, mods.config.flag(HEALTH_INDICATOR, "mobs")),
        ] {
            if shown {
                health_tag::HealthTag {
                    vitals: health_tag::Vitals {
                        health,
                        max_health: Some(20.0),
                        absorption: 0.0,
                        color: HeartColor::Normal,
                    },
                    style,
                }
                .draw_gui(mesh, font, at(x, 14.0), self.scale);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LockerPreview {
    anchor: (f32, f32),
    scale: f32,
    yaw: f32,
    cape: CapeChoice,
}

impl LockerPreview {
    pub fn new(
        ui: &Ui,
        (x, y): (f32, f32),
        height: f32,
        yaw: f32,
        cape: CapeChoice,
        gui_scale: f32,
    ) -> Self {
        let factor = ui.scale() / gui_scale;
        Self {
            anchor: (x * factor, y * factor),
            scale: height * factor / PLAYER_UNITS,
            yaw,
            cape,
        }
    }

    pub fn cape(self) -> CapeChoice {
        self.cape
    }

    pub fn draw(self, mesh: &mut EntityMesh, look: &Look, cape: Option<u16>, textured: bool) {
        let player = PlayerInstance {
            position: Vec3::ZERO,
            body_yaw: 0.0,
            pose: PlayerPose::default(),
            model: look.model,
            textured,
            hurt: false,
            death: 0.0,
            skin: look.skin,
            cape: cape.map(|slot| Cape {
                slot,
                swing: CapeSwing::new([0.0; 3], 0.0, 0.0, 0.0, false),
            }),
            layers: SKIN_PARTS_ALL,
            local: true,
            armour: [None; ARMOUR_SLOTS],
        };
        mesh.showcase_player(&player, self.anchor, self.yaw, self.scale);
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FloatCape {
    choice: CapeChoice,
    anchor: (f32, f32),
    height: f32,
    yaw: f32,
    time: f32,
    wave: f32,
}

impl FloatCape {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ui: &Ui,
        (x, y): (f32, f32),
        height: f32,
        yaw: f32,
        time: f32,
        wave: f32,
        choice: CapeChoice,
        gui_scale: f32,
    ) -> Self {
        let factor = ui.scale() / gui_scale;
        Self {
            choice,
            anchor: (x * factor, y * factor),
            height: height * factor,
            yaw,
            time,
            wave,
        }
    }

    pub fn choice(self) -> CapeChoice {
        self.choice
    }

    pub fn draw(self, mesh: &mut EntityMesh, slot: u16) {
        mesh.floating_cape(&FloatingCape {
            slot,
            anchor: self.anchor,
            height: self.height,
            yaw: self.yaw,
            time: self.time,
            wave: self.wave,
        });
    }
}

#[derive(Debug, Clone)]
pub struct FloatHat {
    item: std::sync::Arc<str>,
    anchor: (f32, f32),
    height: f32,
    yaw: f32,
}

impl FloatHat {
    pub fn new(
        ui: &Ui,
        (x, y): (f32, f32),
        height: f32,
        yaw: f32,
        item: std::sync::Arc<str>,
        gui_scale: f32,
    ) -> Self {
        let factor = ui.scale() / gui_scale;
        Self {
            item,
            anchor: (x * factor, y * factor),
            height: height * factor,
            yaw,
        }
    }

    pub fn item(&self) -> &str {
        &self.item
    }

    pub fn draw(&self, mesh: &mut EntityMesh, worn: &mako_render::WornModel) {
        mesh.floating_model(worn, self.anchor, self.height, self.yaw);
    }
}

fn hit_colour(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::HIT_COLOUR;
    let strength = number(mods, id, "strength", 30.0) / 100.0;
    let color = mods.config.color(id, "color");
    let tint = rgba(color >> 8, strength.clamp(0.0, 1.0));
    p.figure(22.0, 2.0, SKIN, Some(HAIR), None);
    p.figure(68.0, 2.0, SKIN, Some(HAIR), Some(tint));
    p.label(22.0, 39.0, "Normal");
    p.label(68.0, 39.0, "Hit");
}

fn nick(p: &mut Painter, mods: &Mods) {
    let spans: Vec<(String, u32)> = crate::chat::legacy(mods.config.nick_text(), rgb(0xffffff))
        .into_iter()
        .map(|span| {
            let [r, g, b, _] = span
                .color
                .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u32);
            (span.text, r << 16 | g << 8 | b)
        })
        .collect();
    p.tag(45.0, 2.0, &spans);
    p.figure(45.0, 16.0, SKIN, Some(HAIR), None);
}

fn outline(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::BLOCK_OUTLINE;
    let side = 32.0;
    for i in 0..3 {
        p.block(4.0 + i as f32 * side, 8.0, side, Some(GRASS), DIRT);
    }
    let x = 4.0 + side;
    if mods.config.flag(id, "fill") {
        p.rect(
            x,
            8.0,
            side,
            side,
            packed(mods.config.color(id, "fill_color")),
        );
    }
    let width = number(mods, id, "thickness", 2.0) * 0.5;
    let color = packed(mods.config.color(id, "color"));
    p.ui.stroke(p.ox + x, p.oy + 8.0, side, side, color, 0.0, width);
}

fn hurt_cam(p: &mut Painter, mods: &Mods) {
    let strength = number(mods, mako_mods::HURT_CAM, "strength", 100.0) / 100.0;
    let (w, h) = (96.0, 48.0);
    p.rect(0.0, 0.0, w, h, rgb(SKY));
    let angle = (HURT_TILT_DEGREES * strength).to_radians();
    let (sin, cos) = angle.sin_cos();
    let (cx, cy) = (w / 2.0, h / 2.0 + 4.0);
    let room = h - cy - 10.0;
    let half = (w / 2.0 - 2.0).min(room / sin.abs().max(1e-3));
    for step in 0..6 {
        let drop = step as f32 * 1.6;
        let row = |dx: f32| (cx + dx * cos - drop * sin, cy + dx * sin + drop * cos);
        let shade = if step == 0 { GRASS } else { DIRT };
        p.line(row(-half), row(half), 1.8, rgb(shade));
    }
    p.line((cx - 3.0, h / 2.0), (cx + 3.0, h / 2.0), 1.0, rgb(0xffffff));
    p.line((cx, h / 2.0 - 3.0), (cx, h / 2.0 + 3.0), 1.0, rgb(0xffffff));
    let text = format!("Tilt {:.0}°", HURT_TILT_DEGREES * strength);
    p.label(w / 2.0, h + 3.0, &text);
}

fn motion_blur(p: &mut Painter, mods: &Mods) {
    let value = number(mods, mako_mods::MOTION_BLUR, "strength", 5.0);
    let t = ((value - 1.0) / 9.0).clamp(0.0, 1.0);
    let side = 24.0;
    let ghosts = 6;
    for i in (1..=ghosts).rev() {
        let fade = (1.0 - i as f32 / (ghosts as f32 + 1.0)) * t * 0.7;
        let x = 80.0 - i as f32 * 11.0;
        p.rect(x, 6.0, side, side, rgba(ORE, fade));
    }
    p.block(80.0, 6.0, side, None, ORE);
}

fn fullbright(p: &mut Painter, mods: &Mods) {
    let brightness = number(mods, mako_mods::FULLBRIGHT, "brightness", 100.0) / 100.0;
    let side = 16.0;
    let dark = 0.82;
    for (start, shade) in [(4.0, dark), (64.0, dark * (1.0 - brightness))] {
        for i in 0..3 {
            let x = start + i as f32 * side;
            let body = if i == 1 { ORE } else { STONE };
            p.block(x, 4.0, side, None, body);
            p.block(x, 4.0 + side, side, None, STONE);
        }
        p.rect(start, 4.0, side * 3.0, side * 2.0, rgba(0x000000, shade));
    }
    p.label(28.0, 38.0, "Off");
    p.label(88.0, 38.0, "On");
}

fn low_fire(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::LOW_FIRE;
    let lower = number(mods, id, "lower", 50.0) / 100.0;
    let opacity = number(mods, id, "opacity", 100.0) / 100.0;
    let (w, h) = (48.0, 34.0);
    for (start, drop, alpha, name) in [(4.0, 0.0, 1.0, "Off"), (64.0, lower, opacity, "On")] {
        p.rect(start, 2.0, w, h, rgb(SKY));
        let shift = drop * 0.4 * h;
        for (i, height) in FLAME_HEIGHTS.into_iter().enumerate() {
            let x = start + i as f32 * 4.0;
            let top = h - height * 0.8 + shift;
            if top >= h {
                continue;
            }
            p.rect(x, 2.0 + top, 4.0, h - top, rgba(FLAME, alpha));
            let core = top + (h - top) * 0.45;
            p.rect(x + 1.0, 2.0 + core, 2.0, h - core, rgba(FLAME_CORE, alpha));
        }
        p.label(start + w / 2.0, 38.0, name);
    }
}

fn tnt(p: &mut Painter) {
    let side = 24.0;
    for (i, fuse) in [70, 30, 10].into_iter().enumerate() {
        let cx = 15.0 + i as f32 * 30.0;
        let mut text = String::new();
        let color = crate::tnt_timer::label(fuse, &mut text);
        p.tag(cx, 4.0, &[(text, color)]);
        let ticks = fuse as f32;
        let size = side * tnt_swell(ticks);
        let x = cx - size / 2.0;
        let y = 18.0 + side - size;
        p.icon(x, y, size / 16.0, &ItemStack::new(TNT_BLOCK, 1, 0));
        p.round(x, y, size, size, rgba(WHITE, tnt_flash(ticks) * 0.6), 3.0);
    }
}

fn low_health(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::LOW_HEALTH;
    let strength = number(mods, id, "strength", 70.0) / 100.0;
    let hearts = number(mods, id, "hearts", 4.0);
    let (w, h) = (112.0, 52.0);
    p.rect(0.0, 0.0, w, h, rgb(SKY));
    p.rect(0.0, h - 14.0, w, 14.0, rgb(GRASS));
    for (x, y, rw, rh, color, alpha) in border_view::vignette_rects((w, h), strength) {
        p.rect(x, y, rw, rh, rgba(color, alpha));
    }
    p.label(w / 2.0, h + 4.0, &format!("Below {hearts} hearts"));
}

fn chunk_borders(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::CHUNK_BORDERS;
    let side = 32.0;
    let (x0, y0) = (36.0, 6.0);
    p.rect(0.0, 0.0, 104.0, 44.0, rgb(0x4f7f33));
    let line = packed(mods.config.color(id, "color"));
    if mods.config.flag(id, "grid") {
        let faint = rgba(mods.config.color(id, "color") >> 8, 0.45);
        for i in 1..8 {
            let offset = i as f32 * 4.0;
            p.rect(x0 + offset, y0, 1.0, side, faint);
            p.rect(x0, y0 + offset, side, 1.0, faint);
        }
    }
    if mods.config.flag(id, "nearby") {
        let corner = packed(mods.config.color(id, "nearby_color"));
        for dx in [-1.0_f32, 2.0] {
            for dy in [0.0_f32, 1.0] {
                let x = x0 + dx * side;
                let y = y0 + dy * side;
                p.rect(x - 1.0, y - 1.0, 3.0, 3.0, corner);
            }
        }
    }
    p.ui.stroke(p.ox + x0, p.oy + y0, side, side, line, 0.0, 1.0);
}

fn hitbox(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::HITBOX;
    p.round(0.0, 0.0, 96.0, 44.0, rgb(PANEL), 4.0);
    let boxes = [
        ("players", 8.0, 6.0, 24.0, 32.0, SKULL, 3),
        ("mobs", 36.0, 10.0, 24.0, 24.0, PORKCHOP, 0),
        ("other", 64.0, 14.0, 24.0, 16.0, DIAMOND, 0),
    ];
    for (key, x, y, w, h, item, damage) in boxes {
        p.icon(
            x + (w - 16.0) / 2.0,
            y + (h - 16.0) / 2.0,
            1.0,
            &ItemStack::new(item, 1, damage),
        );
        let color = packed(mods.config.color(id, key));
        p.ui.stroke(p.ox + x, p.oy + y, w, h, color, 0.0, 1.0);
    }
}

fn fov_changer(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::FOV_CHANGER;
    let wide = 44.0_f32;
    let normal = 35.0_f32;
    let held = if mods.config.flag(id, "no_sprint") {
        normal
    } else {
        wide
    };
    for (cx, half, name) in [(28.0, wide, "Vanilla"), (84.0, held, "With mod")] {
        p.rect(cx - 25.0, 0.0, 50.0, 42.0, rgb(PANEL));
        let apex = (cx, 38.0);
        for i in 0..=8 {
            let angle = (-half + 2.0 * half * i as f32 / 8.0).to_radians();
            let end = (apex.0 + angle.sin() * 34.0, apex.1 - angle.cos() * 34.0);
            let edge = i == 0 || i == 8;
            p.line(apex, end, 1.0, rgba(WHITE, if edge { 0.9 } else { 0.25 }));
        }
        p.rect(cx - 2.0, 36.0, 4.0, 4.0, rgb(SHIRT));
        p.label(cx, 45.0, name);
    }
}

fn mix(from: u32, to: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let a = ((from >> shift) & 0xff) as f32;
        let b = ((to >> shift) & 0xff) as f32;
        (a + (b - a) * t).round() as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

fn sky_colour(ticks: f32) -> u32 {
    let height = (ticks / 24_000.0 * std::f32::consts::TAU).sin();
    let day = mix(NIGHT, SKY, height * 3.0 + 0.5);
    mix(day, DUSK, (1.0 - height.abs() / 0.25) * 0.5)
}

fn sky_panorama(sky: BuiltinSky) -> &'static [[f32; 4]] {
    static CACHE: [OnceLock<Vec<[f32; 4]>>; 3] = [const { OnceLock::new() }; 3];
    let slot = match sky {
        BuiltinSky::Nebula => 0,
        BuiltinSky::Sunset => 1,
        BuiltinSky::Clean => 2,
    };
    CACHE[slot].get_or_init(|| {
        let mut cells = Vec::with_capacity(SKY_PANORAMA * SKY_ROWS);
        for row in 0..SKY_ROWS {
            let pitch =
                ((SKY_HORIZON - row as f32 - 0.5) / SKY_HORIZON * SKY_TOP_DEGREES).to_radians();
            for col in 0..SKY_PANORAMA {
                let yaw = col as f32 / SKY_PANORAMA as f32 * TAU;
                let dir = Vec3::new(
                    -pitch.cos() * yaw.cos(),
                    pitch.sin(),
                    -pitch.cos() * yaw.sin(),
                );
                cells.push(custom_sky::builtin_color(
                    sky,
                    dir,
                    [col as i32, row as i32, 9],
                ));
            }
        }
        cells
    })
}

fn preview_seconds() -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f32()
}

fn ground_height(x: usize, far: bool) -> f32 {
    let x = (x / 2 * 2) as f32;
    if far {
        (39.0 + (x * 0.05 + 2.0).sin() * 2.0 + (x * 0.17).sin()).round()
    } else {
        (49.0 + (x * 0.09).sin() * 3.0 + (x * 0.23 + 1.0).sin() * 2.0).round()
    }
}

fn shade(color: u32, k: f32) -> Color {
    let [r, g, b, a] = rgb(color);
    [r * k, g * k, b * k, a]
}

fn custom_sky_scene(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::CUSTOM_SKY;
    let choice = mods.config.choice(id, "sky").min(SKY_NAMES.len() - 1);
    let (w, h) = (SKY_W as f32, 60.0);
    let sky = match choice {
        0 => BuiltinSky::Nebula,
        1 => BuiltinSky::Sunset,
        2 => BuiltinSky::Clean,
        _ => {
            pack_sky_scene(p, w, h);
            p.label(w / 2.0, h + 3.0, SKY_NAMES[choice]);
            return;
        }
    };
    let brightness = (number(mods, id, "brightness", 100.0) / 100.0).clamp(0.1, 1.5);
    let speed = (number(mods, id, "speed", 100.0) / 100.0).clamp(0.0, 3.0);
    let turn = (preview_seconds() * speed / SKY_TURN_SECONDS).fract();
    let shift = (turn * SKY_PANORAMA as f32) as usize;
    let (fog, land): ([f32; 3], f32) = match sky {
        BuiltinSky::Nebula => ([0.04, 0.04, 0.09], 0.32),
        BuiltinSky::Sunset => ([1.0, 0.74, 0.40], 0.7),
        BuiltinSky::Clean => ([0.80, 0.89, 0.97], 1.0),
    };
    let cells = sky_panorama(sky);
    for row in 0..SKY_ROWS {
        for col in 0..SKY_W {
            let index = (col + shift + SKY_PANORAMA - SKY_W / 2) % SKY_PANORAMA;
            let [r, g, b, a] = cells[row * SKY_PANORAMA + index];
            let mix = |c: f32, f: f32| (f + (c - f) * a) * brightness;
            let color = [mix(r, fog[0]), mix(g, fog[1]), mix(b, fog[2]), 1.0];
            p.rect(col as f32, row as f32, 1.0, 1.0, color);
        }
    }
    let stars = match sky {
        BuiltinSky::Nebula => 0.9,
        BuiltinSky::Sunset => 0.3,
        BuiltinSky::Clean => 0.0,
    };
    if stars > 0.0 && mods.config.flag(id, "stars") {
        for (x, y) in SKY_STARS {
            p.rect(x, y, 1.0, 1.0, rgba(WHITE, stars));
        }
    }
    if mods.config.flag(id, "sun") {
        match sky {
            BuiltinSky::Sunset => {
                p.rect(41.0, 31.0, 14.0, 14.0, rgba(0xffc070, 0.25));
                p.rect(44.0, 34.0, 8.0, 8.0, rgb(0xfff3c8));
            }
            BuiltinSky::Clean => {
                p.rect(69.0, 5.0, 12.0, 12.0, rgba(WHITE, 0.25));
                p.rect(71.0, 7.0, 8.0, 8.0, rgb(0xfffbe6));
            }
            BuiltinSky::Nebula => {}
        }
    }
    if mods.config.flag(id, "moon") {
        let (x, y, alpha) = match sky {
            BuiltinSky::Nebula => (70.0, 8.0, 1.0),
            BuiltinSky::Sunset => (14.0, 7.0, 0.45),
            BuiltinSky::Clean => (14.0, 9.0, 0.3),
        };
        p.rect(x, y, 6.0, 6.0, rgba(0xe6e8f2, alpha));
        p.rect(x + 1.0, y + 1.0, 2.0, 2.0, rgba(0xb8bccb, alpha));
        p.rect(x + 3.0, y + 3.0, 2.0, 1.0, rgba(0xb8bccb, alpha));
    }
    let far = [
        fog[0] * 0.5 + 0.12,
        fog[1] * 0.5 + 0.16,
        fog[2] * 0.5 + 0.12,
    ];
    for x in 0..SKY_W {
        let top = ground_height(x, true);
        p.rect(
            x as f32,
            top,
            1.0,
            h - top,
            [far[0] * land, far[1] * land, far[2] * land, 1.0],
        );
    }
    for x in 0..SKY_W {
        let top = ground_height(x, false);
        p.rect(x as f32, top, 1.0, 2.0, shade(GRASS, land));
        p.rect(x as f32, top + 2.0, 1.0, h - top - 2.0, shade(DIRT, land));
    }
    p.label(w / 2.0, h + 3.0, SKY_NAMES[choice]);
}

fn pack_sky_scene(p: &mut Painter, w: f32, h: f32) {
    p.rect(0.0, 0.0, w, h, rgb(0x10151f));
    let (tile, gap) = (20.0, 2.0);
    let left = (w - tile * 3.0 - gap * 2.0) / 2.0;
    let top = (h - tile * 2.0 - gap) / 2.0;
    for face in 0..6 {
        let x = left + (face % 3) as f32 * (tile + gap);
        let y = top + (face / 3) as f32 * (tile + gap);
        let (from, to) = match face {
            0 => (0x1b2433, 0x1b2433),
            1 => (0x2c4a85, 0x2c4a85),
            _ => (0x2c4a85, 0x8fb6ff),
        };
        for band in 0..5 {
            let color = mix(from, to, band as f32 / 4.0);
            p.rect(x, y + band as f32 * 4.0, tile, 4.0, rgb(color));
        }
        if face >= 2 {
            p.rect(x, y + 14.0, tile, 6.0, rgb(0x3b5a2c));
        }
    }
}

fn environment(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::ENVIRONMENT;
    let time = mods.config.choice(id, "time").min(TIME_NAMES.len() - 1);
    let weather = mods
        .config
        .choice(id, "weather")
        .min(WEATHER_NAMES.len() - 1);
    let ticks = match time {
        0 => PRESET_TICKS[1],
        5 => number(mods, id, "custom_time", 6000.0),
        index => PRESET_TICKS[index - 1],
    };
    let (w, h) = (116.0, 40.0);
    p.rect(0.0, 0.0, w, h, rgb(sky_colour(ticks)));
    let angle = ticks / 24_000.0 * std::f32::consts::TAU;
    let (body, color, phase) = if angle.sin() >= 0.0 {
        (6.0, 0xffe680, angle)
    } else {
        (5.0, 0xe8e8f0, angle + std::f32::consts::PI)
    };
    let bx = w / 2.0 - phase.cos() * 46.0;
    let by = 32.0 - phase.sin() * 26.0;
    p.round(
        bx - body,
        by - body,
        body * 2.0,
        body * 2.0,
        rgb(color),
        body,
    );
    if !mods.config.flag(id, "hide_clouds") {
        let cloud = rgba(WHITE, 0.85);
        for (x, y, cw) in [(10.0, 6.0, 26.0), (62.0, 10.0, 32.0), (88.0, 3.0, 20.0)] {
            p.round(x, y, cw, 6.0, cloud, 3.0);
            p.round(x + 5.0, y - 3.0, cw - 12.0, 6.0, cloud, 3.0);
        }
    }
    let fog = match mods.config.choice(id, "fog") {
        0 => 0.7,
        1 => 0.45,
        2 => 0.2,
        _ => (99.0 - number(mods, id, "fog_distance", 90.0)) / 24.0 * 0.7,
    };
    for step in 0..4 {
        let alpha = fog * (step + 1) as f32 / 4.0;
        p.rect(0.0, 20.0 + step as f32 * 3.0, w, 3.0, rgba(FOG, alpha));
    }
    p.rect(0.0, 32.0, w, 8.0, rgb(0x4f7f33));
    p.rect(0.0, 32.0, w, 8.0, rgba(FOG, fog * 0.6));
    if weather >= 2 {
        let dark = if weather == 3 { 0.55 } else { 0.35 };
        p.rect(0.0, 0.0, w, h, rgba(0x303040, dark));
        for i in 0..10 {
            let x = 6.0 + i as f32 * 11.0;
            let y = 4.0 + (i % 3) as f32 * 9.0;
            p.line((x, y), (x - 3.0, y + 8.0), 1.0, rgba(0xa0b4ff, 0.8));
        }
    }
    if weather == 3 {
        let bolt = rgb(0xfff5a0);
        p.line((58.0, 0.0), (52.0, 14.0), 1.5, bolt);
        p.line((52.0, 14.0), (60.0, 16.0), 1.5, bolt);
        p.line((60.0, 16.0), (50.0, 32.0), 1.5, bolt);
    }
    let name = if time == 0 && weather == 0 {
        "Server".to_owned()
    } else {
        format!("{} - {}", TIME_NAMES[time], WEATHER_NAMES[weather])
    };
    p.label(w / 2.0, 43.0, &name);
}

fn nametag(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::NAMETAG;
    let scale = number(mods, id, "scale", 1.0).clamp(0.5, 2.0);
    let shadow = mods.config.flag(id, "shadow");
    let cx = 48.0;
    let name = "Mako";
    let width = p.frame.font.width(name) * scale;
    let height = 9.0 * scale + 1.0;
    let y = 22.0 - height;
    if mods.config.flag(id, "background") {
        let back = rgba(0, TAG_BACK);
        p.rect(
            cx - width / 2.0 - scale,
            y,
            width + 2.0 * scale,
            height,
            back,
        );
    }
    p.text(cx, y + scale, name, rgb(WHITE), scale, shadow);
    p.icon(cx - 16.0, 26.0, 2.0, &ItemStack::new(SKULL, 1, 3));
}

fn titles(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::TITLES;
    let k = number(mods, id, "scale", 70.0) / 100.0;
    let alpha = number(mods, id, "opacity", 100.0) / 100.0;
    let (w, h) = (128.0, 80.0);
    p.rect(0.0, 0.0, w, h, rgb(PANEL));
    p.rect(14.0, 70.0, 100.0, 6.0, rgba(0, 0.5));
    if mods.config.flag(id, "titles") {
        let title = 3.0 * k;
        let block = 8.0 * title + 12.0 * k + 2.0;
        let shift = number(mods, id, "offset", 0.0) / 100.0 * h;
        let y = (8.0 + shift).clamp(1.0, (h - block - 14.0).max(1.0));
        p.text(w / 2.0, y, "Win!", rgba(WHITE, alpha), title, true);
        let sub_y = y + 8.0 * title + 2.0;
        p.text(
            w / 2.0,
            sub_y,
            "Round 1",
            rgba(0xffff55, alpha),
            1.5 * k,
            true,
        );
    }
    if mods.config.flag(id, "action_bar") {
        p.text(w / 2.0, 60.0, "Welcome back", rgb(0x55ff55), 1.0, true);
    }
}

fn boss_bar(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::BOSS_BAR;
    let k = number(mods, id, "scale", 100.0) / 100.0;
    let offset = number(mods, id, "offset", 0.0) * 0.5;
    let (w, h) = (140.0, 76.0);
    p.rect(0.0, 0.0, w, h, rgb(PANEL));
    if mods.config.flag(id, "hide") {
        p.label(w / 2.0, h / 2.0 - 4.0, "Hidden");
        return;
    }
    let top = 16.0 + offset;
    let width = 91.0 * k;
    let x = (w - width) / 2.0;
    p.rect(x, top, width, 5.0 * k, rgb(0x555555));
    p.rect(x, top, width * 0.6, 5.0 * k, rgb(0xb040e0));
    if mods.config.flag(id, "name") {
        p.text(
            w / 2.0,
            top - 9.0 * k - 1.0,
            "Ender Dragon",
            rgb(WHITE),
            k,
            true,
        );
    }
}

fn back_alpha(mods: &Mods, id: &str, vanilla: f32) -> f32 {
    (vanilla * number(mods, id, "background", 100.0) / 100.0).clamp(0.0, 1.0)
}

fn particles(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::PARTICLE_CHANGER;
    let crits = number(mods, id, "crit_multiplier", 1.0)
        .round()
        .clamp(1.0, 5.0) as usize;
    let sharp = number(mods, id, "sharpness_multiplier", 1.0)
        .round()
        .clamp(1.0, 5.0) as usize;
    let size = 2.4 * number(mods, id, "size", 100.0).clamp(50.0, 200.0) / 100.0;
    p.figure(50.0, 6.0, SKIN, Some(HAIR), None);
    let mut seed = 0x2545_f491u32;
    let mut next = |range: f32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * range
    };
    for (count, color, left) in [(crits, 0xf0e6c8, true), (sharp, 0x5ad2ff, false)] {
        for _ in 0..8 * count {
            let dx = 6.0 + next(30.0);
            let x = if left { 50.0 - dx } else { 50.0 + dx };
            let y = 2.0 + next(34.0);
            p.rect(x - size / 2.0, y - size / 2.0, size, size, rgb(color));
        }
    }
    p.label(22.0, 41.0, "Crit");
    p.label(78.0, 41.0, "Sharpness");
}

fn waypoints(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::WAYPOINTS;
    let (w, h) = (140.0, 70.0);
    let ground = 52.0;
    p.rect(0.0, 0.0, w, ground, rgb(0x78a7ff));
    p.rect(0.0, ground, w, h - ground, rgb(0x5b8c3a));
    p.rect(0.0, ground, w, 2.0, rgb(0x6fa64a));
    let max = number(mods, id, "max_distance", 0.0);
    let beacon = mods.config.flag(id, "beacon");
    let distance = mods.config.flag(id, "distance");
    for (cx, base, name, meters, color) in [
        (40.0, ground + 6.0, "Home", 128, 0x55ffff),
        (104.0, ground - 2.0, "Base", 2350, 0xffaa00),
    ] {
        if max > 0.0 && f64::from(meters) > f64::from(max) {
            continue;
        }
        if beacon {
            p.line((cx, base), (cx, 0.0), 2.0, rgba(color, 0.6));
        }
        let label = if distance {
            format!("{name} [{meters}m]")
        } else {
            name.to_owned()
        };
        let lw = p.width(&label);
        let top = base - 26.0;
        p.rect(cx - lw / 2.0 - 2.0, top - 1.0, lw + 4.0, 10.0, rgba(0, 0.4));
        p.text(cx, top, &label, rgb(color), 1.0, false);
    }
}

fn chat(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::CHAT;
    let (w, h) = (140.0, 64.0);
    p.rect(0.0, 0.0, w, h, rgb(PANEL));
    let stamp = if mods.config.flag(id, "timestamps") {
        "[12:04] "
    } else {
        ""
    };
    let mut lines: Vec<(String, Option<&str>)> = vec![
        (format!("{stamp}<Alex> nice clutch"), None),
        (format!("{stamp}Steve joined the game"), None),
    ];
    if mods.config.flag(id, "stack") {
        lines.push((format!("{stamp}<Steve> gg"), Some(" [x3]")));
    } else {
        for _ in 0..3 {
            lines.push((format!("{stamp}<Steve> gg"), None));
        }
    }
    let back = back_alpha(mods, id, 0.5);
    let line_h = 9.0;
    let top = h - 4.0 - line_h * lines.len() as f32;
    p.rect(
        2.0,
        top - 1.0,
        w - 20.0,
        line_h * lines.len() as f32 + 1.0,
        rgba(0, back),
    );
    for (row, (text, count)) in lines.iter().enumerate() {
        let y = top + line_h * row as f32;
        let color = if text.contains("joined") {
            0xffff55
        } else {
            WHITE
        };
        let end = p.text_at(4.0, y, text, rgb(color), 1.0, true);
        if let Some(count) = count {
            p.text_at(4.0 + end, y, count, rgb(0xaaaaaa), 1.0, true);
        }
    }
}

fn tab_list(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::TAB_LIST;
    let (w, h) = (140.0, 76.0);
    p.rect(0.0, 0.0, w, h, rgb(PANEL));
    let k = number(mods, id, "scale", 100.0) / 100.0;
    let numbers = mods.config.flag(id, "ping_numbers");
    let back = back_alpha(mods, id, 0.5);
    let players = [("Steve", 23), ("Alex", 61), ("Jeb", 148), ("Notch", 310)];
    let header = mods.config.flag(id, "header").then_some("Mako Network");
    let footer = mods.config.flag(id, "footer").then_some("makoclient.com");
    let ping_w = if numbers {
        p.width("310ms") + 2.0
    } else {
        12.0
    };
    let name_w = players
        .iter()
        .map(|(name, _)| p.width(name))
        .fold(0.0, f32::max);
    let list_w = ((name_w + ping_w + 6.0) * k).max(header.map_or(0.0, |t| p.width(t) * k) + 4.0);
    let row_h = 9.0 * k;
    let extra = |text: Option<&str>| if text.is_some() { row_h + 2.0 } else { 0.0 };
    let total = extra(header) + row_h * players.len() as f32 + extra(footer) + 2.0;
    let x = (w - list_w - 2.0) / 2.0;
    let mut y = ((h - total) / 2.0).max(1.0);
    p.rect(x, y, list_w + 2.0, total, rgba(0, back));
    y += 1.0;
    if let Some(text) = header {
        p.text(w / 2.0, y, text, rgb(WHITE), k, true);
        y += row_h + 2.0;
    }
    for (name, ping) in players {
        p.rect(x + 1.0, y, list_w, row_h - 1.0, rgba(WHITE, 0.125));
        p.text_at(x + 2.0 * k, y, name, rgb(WHITE), k, true);
        let right = x + 1.0 + list_w;
        if numbers {
            let value = format!("{ping}ms");
            let color = match ping {
                0..100 => 0x55ff55,
                100..200 => 0xffff55,
                _ => 0xff5555,
            };
            p.text_at(
                right - (p.width(&value) + 1.0) * k,
                y,
                &value,
                rgb(color),
                k,
                true,
            );
        } else {
            let bars = match ping {
                0..150 => 5,
                150..300 => 3,
                _ => 1,
            };
            for bar in 0..5 {
                let height = (bar + 1) as f32 * 1.4 * k;
                let color = if bar < bars {
                    rgb(0x55ff55)
                } else {
                    rgba(0, 0.5)
                };
                p.rect(
                    right - (11.0 - bar as f32 * 2.0) * k,
                    y + row_h - 2.0 - height,
                    k,
                    height,
                    color,
                );
            }
        }
        y += row_h;
    }
    if let Some(text) = footer {
        p.text(w / 2.0, y + 2.0, text, rgb(0xaaaaaa), k, true);
    }
}

fn glint(p: &mut Painter, mods: &Mods) {
    let id = mako_mods::GLINT_COLOR;
    let strength = number(mods, id, "strength", 100.0);
    let tint = mako_mods::glint_tint(mods.config.color(id, "color"), strength);
    p.ui.set_glint_tint(tint);
    let enchanted = |item: u16| {
        let mut stack = ItemStack::new(item, 1, 0);
        stack.enchantments.push(Enchantment { id: 16, level: 1 });
        stack
    };
    let items = p.frame.items;
    items.draw(p.ui, p.ox + 2.0, p.oy + 1.0, &enchanted(DIAMOND_SWORD));
    items.draw(p.ui, p.ox + 22.0, p.oy + 1.0, &enchanted(BOW));
    p.ui.set_glint_tint(mods.visual.glint.tint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_health_preview_keeps_models_when_mob_hearts_are_disabled() {
        let preview = HealthPreview {
            origin: (0.0, 0.0),
            scale: 1.0,
            mouse: (88.0, 36.0),
        };
        let font = BitmapFont::from_atlas(&[]);
        let look = Look {
            model: mako_world::SkinModel::Classic,
            skin: None,
            cape: None,
        };
        let mut mods = Mods::new(mako_mods::ModConfig::default(), None);
        let mut mesh = EntityMesh::default();
        preview.draw(&mut mesh, &font, &mods, &look, true);
        let with_hearts = mesh.quad_count();
        mesh.clear();
        mods.config
            .set_value(HEALTH_INDICATOR, "mobs", SettingValue::Bool(false));
        preview.draw(&mut mesh, &font, &mods, &look, true);
        assert_eq!(with_hearts - mesh.quad_count(), 15);
        assert!(mesh.quad_count() > 72);
    }

    #[test]
    fn sky_previews_cache_one_panorama_per_sky() {
        for sky in [BuiltinSky::Nebula, BuiltinSky::Sunset, BuiltinSky::Clean] {
            let cells = sky_panorama(sky);
            assert_eq!(cells.len(), SKY_PANORAMA * SKY_ROWS);
            assert!(cells.iter().flatten().all(|c| c.is_finite()));
            assert!(std::ptr::eq(cells, sky_panorama(sky)));
        }
        let top = |sky| sky_panorama(sky)[0][2];
        assert!(top(BuiltinSky::Nebula) < top(BuiltinSky::Clean));
        assert!(ground_height(10, true) < ground_height(10, false));
    }

    #[test]
    fn every_scene_mod_exists_and_has_no_hud_element() {
        for info in mako_mods::BUILTIN {
            if size(info.id).is_some() {
                assert!(info.hud.is_none(), "{}", info.id);
            }
        }
        for id in [
            mako_mods::HIT_COLOUR,
            mako_mods::NICK_HIDER,
            mako_mods::BLOCK_OUTLINE,
            mako_mods::HURT_CAM,
            mako_mods::MOTION_BLUR,
            mako_mods::FULLBRIGHT,
            mako_mods::GLINT_COLOR,
            mako_mods::TNT_COUNTDOWN,
            mako_mods::LOW_FIRE,
            mako_mods::LOW_HEALTH,
            mako_mods::CHUNK_BORDERS,
            mako_mods::HITBOX,
            mako_mods::FOV_CHANGER,
            mako_mods::ENVIRONMENT,
            mako_mods::CUSTOM_SKY,
            mako_mods::NAMETAG,
            mako_mods::TITLES,
            mako_mods::BOSS_BAR,
        ] {
            assert!(mako_mods::find(id).is_some(), "{id}");
            assert!(size(id).is_some(), "{id}");
        }
    }

    #[test]
    fn mixing_colours_reaches_both_ends() {
        assert_eq!(mix(0x000000, 0xffffff, 0.0), 0x000000);
        assert_eq!(mix(0x000000, 0xffffff, 1.0), 0xffffff);
        assert_eq!(mix(0x000000, 0xfefefe, 0.5), 0x7f7f7f);
        assert_eq!(mix(0x102030, 0xffffff, -3.0), 0x102030);
    }

    #[test]
    fn the_sky_is_blue_at_noon_dark_at_midnight_and_warm_at_sunset() {
        assert_eq!(sky_colour(6000.0), SKY);
        assert_eq!(sky_colour(18_000.0), NIGHT);
        let sunset = sky_colour(12_000.0);
        assert_ne!(sunset, SKY);
        assert_ne!(sunset, NIGHT);
        assert!((sunset >> 16) > (sunset & 0xff));
    }
}
