use glam::Vec3;
use mako_mods::HEALTH_INDICATOR;
use mako_render::hearts::HeartColor;
use mako_render::{
    ARMOUR_SLOTS, CAPE_SEGMENTS, Cape, CapeSwing, EntityMesh, HealthLabel, MobInstance, MobKind,
    MobLook, PlayerInstance, PlayerPose, Ui, rgb, rgba,
};
use mako_world::{ItemStack, SKIN_PARTS_ALL};

use crate::cosmetics::CapeChoice;
use crate::font::BitmapFont;
use crate::health_tag;
use crate::hitbox::{Group, HitboxStyle};
use crate::hud_mods::HudFrame;
use crate::mods::Mods;
use crate::skins::Look;
use crate::widgets::Rect;

mod scenes;
mod stage;

use stage::Stage;

const PANEL: u32 = 0x2b3a4a;
const SKULL: u16 = 397;
const PORKCHOP: u16 = 319;
const DIAMOND: u16 = 264;
const PLAYER_UNITS: f32 = 2.0;

pub fn size(id: &str) -> Option<(f32, f32)> {
    Some(match id {
        mako_mods::HITBOX => (128.0, 46.0),
        mako_mods::HIT_COLOUR
        | mako_mods::NICK_HIDER
        | mako_mods::BLOCK_OUTLINE
        | mako_mods::HURT_CAM
        | mako_mods::MOTION_BLUR
        | mako_mods::FULLBRIGHT
        | mako_mods::GLINT_COLOR
        | mako_mods::TNT_COUNTDOWN
        | mako_mods::LOW_FIRE
        | mako_mods::LOW_HEALTH
        | mako_mods::CHUNK_BORDERS
        | mako_mods::FOV_CHANGER
        | mako_mods::ENVIRONMENT
        | mako_mods::NAMETAG
        | mako_mods::TITLES
        | mako_mods::BOSS_BAR
        | mako_mods::SCOREBOARD
        | mako_mods::CHAT
        | mako_mods::WAYPOINTS
        | mako_mods::PARTICLE_CHANGER
        | mako_mods::TAB_LIST
        | mako_mods::FREELOOK
        | mako_mods::ZOOM
        | mako_mods::CUSTOM_CROSSHAIR
        | mako_mods::FLY_BOOST
        | mako_mods::SHADERS
        | mako_mods::MENU_BLUR
        | mako_mods::VIEW_MODEL
        | mako_mods::OLD_ANIMATIONS
        | mako_mods::SMOOTH_SWAP
        | mako_mods::ITEMS_2D
        | mako_mods::ITEM_PHYSICS
        | mako_mods::WAVY_CAPE
        | mako_mods::SCROLL_TOOLTIPS
        | mako_mods::HEALTH_INDICATOR
        | mako_mods::TOGGLE_SPRINT
        | mako_mods::TOGGLE_SNEAK
        | mako_mods::TRADE_INDICATOR
        | mako_mods::COMBO
        | mako_mods::BLOCK_INFO
        | mako_mods::NOW_PLAYING => (scenes::W, scenes::H),
        _ => return None,
    })
}

pub fn paint(
    ui: &mut Ui,
    id: &str,
    mods: &Mods,
    frame: &HudFrame,
    (ox, oy): (f32, f32),
    bleed: Rect,
) {
    if id == mako_mods::HITBOX {
        hitbox(&mut Painter { ui, ox, oy, frame }, mods);
        return;
    }
    let area = (ox + bleed.x, oy + bleed.y, bleed.w, bleed.h);
    let clip = ui.narrow_clip(area);
    let mut s = Stage::new(ui, frame, (ox, oy), bleed);
    match id {
        mako_mods::HIT_COLOUR => scenes::hit_colour(&mut s, mods),
        mako_mods::NICK_HIDER => scenes::nick_hider(&mut s, mods),
        mako_mods::BLOCK_OUTLINE => scenes::block_outline(&mut s, mods),
        mako_mods::HURT_CAM => scenes::hurt_cam(&mut s, mods),
        mako_mods::MOTION_BLUR => scenes::motion_blur(&mut s, mods),
        mako_mods::FULLBRIGHT => scenes::fullbright(&mut s, mods),
        mako_mods::GLINT_COLOR => scenes::glint(&mut s, mods),
        mako_mods::TNT_COUNTDOWN => scenes::tnt(&mut s),
        mako_mods::LOW_FIRE => scenes::low_fire(&mut s, mods),
        mako_mods::LOW_HEALTH => scenes::low_health(&mut s, mods),
        mako_mods::CHUNK_BORDERS => scenes::chunk_borders(&mut s, mods),
        mako_mods::FOV_CHANGER => scenes::fov_changer(&mut s, mods),
        mako_mods::ENVIRONMENT => scenes::environment(&mut s, mods),
        mako_mods::NAMETAG => scenes::nametag(&mut s, mods),
        mako_mods::TITLES => scenes::titles(&mut s, mods),
        mako_mods::BOSS_BAR => scenes::boss_bar(&mut s, mods),
        mako_mods::SCOREBOARD => scenes::scoreboard(&mut s, mods),
        mako_mods::CHAT => scenes::chat(&mut s, mods),
        mako_mods::WAYPOINTS => scenes::waypoints(&mut s, mods),
        mako_mods::PARTICLE_CHANGER => scenes::particles(&mut s, mods),
        mako_mods::TAB_LIST => scenes::tab_list(&mut s, mods),
        mako_mods::FREELOOK => scenes::freelook(&mut s, mods),
        mako_mods::ZOOM => scenes::zoom(&mut s, mods),
        mako_mods::CUSTOM_CROSSHAIR => scenes::crosshair(&mut s, mods),
        mako_mods::FLY_BOOST => scenes::fly_boost(&mut s, mods),
        mako_mods::SHADERS => scenes::shaders(&mut s),
        mako_mods::MENU_BLUR => scenes::menu_blur(&mut s, mods),
        mako_mods::VIEW_MODEL => scenes::view_model(&mut s, mods),
        mako_mods::OLD_ANIMATIONS => scenes::old_animations(&mut s, mods),
        mako_mods::SMOOTH_SWAP => scenes::smooth_swap(&mut s, mods),
        mako_mods::ITEMS_2D => scenes::items_2d(&mut s),
        mako_mods::ITEM_PHYSICS => scenes::item_physics(&mut s),
        mako_mods::WAVY_CAPE => scenes::wavy_cape(&mut s),
        mako_mods::SCROLL_TOOLTIPS => scenes::scroll_tooltips(&mut s, mods),
        mako_mods::HEALTH_INDICATOR => scenes::health(&mut s, mods),
        mako_mods::TOGGLE_SPRINT => scenes::toggle_sprint(&mut s, mods),
        mako_mods::TOGGLE_SNEAK => scenes::toggle_sneak(&mut s, mods),
        mako_mods::TRADE_INDICATOR => scenes::trade(&mut s, mods),
        mako_mods::COMBO => scenes::combo(&mut s, mods),
        mako_mods::BLOCK_INFO => scenes::block_info(&mut s, mods),
        mako_mods::NOW_PLAYING => scenes::now_playing(&mut s, mods),
        _ => {}
    }
    ui.restore_clip(clip);
}

pub const BACKDROP_HEIGHT: f32 = scenes::H;

pub fn backdrop(ui: &mut Ui, frame: &HudFrame, area: Rect, scale: f32) {
    let base = ui.scale();
    let clip = ui.narrow_clip((area.x, area.y, area.w, area.h));
    ui.set_scale(base * scale);
    let local = Rect::new(0.0, 0.0, area.w / scale, area.h / scale);
    let origin = (area.x / scale, area.y / scale);
    Stage::new(ui, frame, origin, local).world(local.h * 0.72);
    ui.set_scale(base);
    ui.restore_clip(clip);
}

struct Painter<'u, 'f> {
    ui: &'u mut Ui,
    ox: f32,
    oy: f32,
    frame: &'f HudFrame<'f>,
}

impl Painter<'_, '_> {
    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: mako_render::Color) {
        let at = |(x, y): (f32, f32)| (self.ox + x, self.oy + y);
        self.ui.line(at(from), at(to), width, color);
    }

    fn round(&mut self, x: f32, y: f32, w: f32, h: f32, color: mako_render::Color, radius: f32) {
        self.ui.rect(self.ox + x, self.oy + y, w, h, color, radius);
    }

    fn icon(&mut self, x: f32, y: f32, k: f32, stack: &ItemStack) {
        let items = self.frame.items;
        let base = self.ui.scale();
        self.ui.set_scale(base * k);
        items.draw(self.ui, (self.ox + x) / k, (self.oy + y) / k, stack);
        self.ui.set_scale(base);
    }
}

fn packed(rgba_value: u32) -> mako_render::Color {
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

    /// The feet, the height and the yaw, in GUI pixels and degrees.
    pub fn placement(self) -> ((f32, f32), f32, f32) {
        (self.anchor, self.scale * PLAYER_UNITS, self.yaw)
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
                shape: [CapeSwing::REST; CAPE_SEGMENTS],
            }),
            layers: SKIN_PARTS_ALL,
            local: true,
            armour: [None; ARMOUR_SLOTS],
        };
        mesh.showcase_player(&player, self.anchor, self.yaw, self.scale);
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

    /// The centre, the height and the yaw, in GUI pixels and degrees.
    pub fn placement(&self) -> ((f32, f32), f32, f32) {
        (self.anchor, self.height, self.yaw)
    }

    pub fn draw(&self, mesh: &mut EntityMesh, worn: &mako_render::WornModel) {
        mesh.floating_model(worn, self.anchor, self.height, self.yaw);
    }
}

fn hitbox(p: &mut Painter, mods: &Mods) {
    let style = HitboxStyle::from_config(&mods.config);
    p.round(0.0, 0.0, 128.0, 46.0, rgb(PANEL), 4.0);
    let boxes = [
        (Group::Player, style.show_self, 6.0, 8.0, 32.0, SKULL, 3),
        (
            Group::Player,
            style.shows(Group::Player),
            36.0,
            8.0,
            32.0,
            SKULL,
            3,
        ),
        (
            Group::Mob,
            style.shows(Group::Mob),
            66.0,
            16.0,
            24.0,
            PORKCHOP,
            0,
        ),
        (
            Group::Other,
            style.shows(Group::Other),
            96.0,
            24.0,
            16.0,
            DIAMOND,
            0,
        ),
    ];
    for (group, shown, x, y, h, item, damage) in boxes {
        let (w, shift) = (20.0, 6.0);
        let front = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
        let back = front.map(|(x, y)| (x + shift, y - shift));
        let color = packed(style.color(group));
        let width = style.line_width * 0.5;
        let far = |p: &mut Painter| {
            for i in 0..4 {
                p.line(back[i], back[(i + 1) % 4], width, color);
                p.line(front[i], back[i], width, color);
            }
        };
        if shown && !style.over_body {
            far(p);
        }
        p.icon(
            x - 1.0,
            y + h / 2.0 - 12.0,
            1.5,
            &ItemStack::new(item, 1, damage),
        );
        if !shown {
            continue;
        }
        if style.over_body {
            far(p);
        }
        for i in 0..4 {
            p.line(front[i], front[(i + 1) % 4], width, color);
        }
        if group == Group::Other {
            continue;
        }
        let eye = y + h * 0.2;
        if style.eye_line {
            p.line((x, eye), (x + w, eye), width, packed(style.eye_color));
        }
        if style.look_line {
            let from = (x + w / 2.0, eye);
            p.line(from, (x + w + 8.0, eye), width, packed(style.look_color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_mods::SettingValue;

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
    fn scene_mods_exist_and_share_one_stage() {
        let mut scenes = 0;
        for info in mako_mods::BUILTIN {
            match size(info.id) {
                Some(size) if info.id != mako_mods::HITBOX => {
                    assert_eq!(size, (scenes::W, scenes::H), "{}", info.id);
                    scenes += 1;
                }
                _ => {}
            }
        }
        assert_eq!(scenes, 41);
    }

    #[test]
    fn every_scene_draws_something_inside_its_well() {
        let font = BitmapFont::from_atlas(&[]);
        let items = crate::items::ItemIcons::default();
        let inventory = mako_world::Inventory::default();
        let lang = crate::chat::Translations::default();
        let frame = HudFrame {
            font: &font,
            items: &items,
            inventory: &inventory,
            lang: &lang,
            server_ui: None,
            fps: 0,
            ping: None,
            item_count: None,
            playtime: 0,
            day: None,
            stopwatch: std::time::Duration::ZERO,
            combo: 0,
            trade: None,
            ender_pearl: None,
            golden_apple: None,
            server: None,
            server_icon: None,
            memory: None,
            cps: (0, 0),
            keys: crate::hud_mods::Keys::default(),
            position: None,
            yaw: 0.0,
            sprint: crate::hud_mods::SprintState::default(),
            sneak_toggled: false,
            potions: &[],
            block: None,
            packs: &[],
            server_pack: None,
            speed: None,
            saturation: None,
            action_bar: None,
            now_playing: None,
            doll: false,
            modern: None,
            sample: true,
        };
        let mods = Mods::new(mako_mods::ModConfig::default(), None);
        let bleed = Rect::new(-10.0, -10.0, scenes::W + 20.0, scenes::H + 20.0);
        for info in mako_mods::BUILTIN {
            if size(info.id).is_none() || info.id == mako_mods::HITBOX {
                continue;
            }
            let mut ui = Ui::new();
            ui.begin(1280, 720, 4.0);
            paint(&mut ui, info.id, &mods, &frame, (20.0, 20.0), bleed);
            assert!(ui.quad_count() > 20, "{}", info.id);
            assert!(ui.quad_count() < 60_000, "{}", info.id);
        }
    }
}
