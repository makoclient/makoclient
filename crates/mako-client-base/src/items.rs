use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use mako_assets::{
    BANNER_TEXTURE_AT, GuiAtlas, HeldModel, ICON, ItemModel, ItemModels, Layer, banner_slot_origin,
    frame_key,
};
use mako_render::tile_mesh::dye_color;
use mako_render::{Color, HeldItem, Ui, rgb, skull_gui_uv_shift};
use mako_world::item_data::{ITEM_BOW, durability, item_model, max_damage};
use mako_world::{BlockState, ItemStack, Worn};
use rustc_hash::FxHashMap;

use crate::banner_tex::{BannerSlots, BannerSpec};
use crate::font::BitmapFont;
use crate::hand;
use crate::needles;
use crate::skins::Skins;

const WHITE: u32 = 0xffffff;
const COUNT_RED: u32 = 0xff5555;
const LEATHER: u32 = 0xa06540;
const WATER_BOTTLE: u32 = 0x385dc6;
const SPRUCE_LEAVES: u32 = 0x619961;
const BIRCH_LEAVES: u32 = 0x80a755;
const BASIC_FOLIAGE: u32 = 0x48b518;
const LILY_PAD: u32 = 0x71c35c;
const FIREWORK_DEFAULT: u32 = 0x8a8a8a;
const SPAWN_EGG: u16 = 383;
const FIREWORK_STAR: u16 = 402;
const EGG_FALLBACK: [u32; 2] = [0xffffff, 0xffffff];

const EGG_COLOURS: [(i16, [u32; 2]); 27] = [
    (50, [0x0da70b, 0x000000]),
    (51, [0xc1c1c1, 0x494949]),
    (52, [0x342d27, 0xa80e0e]),
    (54, [0x00afaf, 0x799c65]),
    (55, [0x51a03e, 0x7ebf6e]),
    (56, [0xf9f9f9, 0xbcbcbc]),
    (57, [0xea9393, 0x4c7129]),
    (58, [0x161616, 0x000000]),
    (59, [0x0c424e, 0xa80e0e]),
    (60, [0x6e6e6e, 0x303030]),
    (61, [0xf6b201, 0xfff87e]),
    (62, [0x340000, 0xfcfc00]),
    (65, [0x4c3e30, 0x0f0f0f]),
    (66, [0x340000, 0x51a03e]),
    (67, [0x161616, 0x6e6e6e]),
    (68, [0x5a8272, 0xf17d30]),
    (90, [0xf0a5a2, 0xdb635f]),
    (91, [0xe7e7e7, 0xffb5b5]),
    (92, [0x443626, 0xa1a1a1]),
    (93, [0xa1a1a1, 0xff0000]),
    (94, [0x223b4d, 0x708899]),
    (95, [0xd7d3d3, 0xceaf96]),
    (96, [0xa00f10, 0xb7b7b7]),
    (98, [0xefde7d, 0x564434]),
    (100, [0xc09e7d, 0xeee500]),
    (101, [0x995f40, 0x734831]),
    (120, [0x563c31, 0xbd8b72]),
];

fn egg_colour(entity: i16, layer: u8) -> u32 {
    let colours = EGG_COLOURS
        .iter()
        .find(|(id, _)| *id == entity)
        .map_or(EGG_FALLBACK, |(_, colours)| *colours);
    colours[usize::from(layer & 1)]
}

#[derive(Debug, Default)]
struct Turns {
    compass: AtomicU32,
    clock: AtomicU32,
    shiny_potions: AtomicBool,
}

impl Clone for Turns {
    fn clone(&self) -> Self {
        Self {
            compass: AtomicU32::new(self.compass.load(Ordering::Relaxed)),
            clock: AtomicU32::new(self.clock.load(Ordering::Relaxed)),
            shiny_potions: AtomicBool::new(self.shiny_potions.load(Ordering::Relaxed)),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ItemIcons {
    models: ItemModels,
    grass: u32,
    foliage: u32,
    compass: Vec<[f32; 3]>,
    clock: Vec<[f32; 3]>,
    turns: Turns,
    banners: Arc<Mutex<BannerSlots>>,
    skins: Arc<Skins>,
    icons: std::collections::HashMap<String, [f32; 3]>,
    cit: mako_assets::CitIcons,
    cit_models: CitModels,
    block_models: OnceLock<std::collections::HashMap<u16, HeldModel>>,
}

/// The held models with a CIT picture, by model name and the corner of the picture in the atlas.
type CitModels = FxHashMap<&'static str, FxHashMap<[u32; 2], HeldModel>>;

fn icon_corner(icon: [f32; 3]) -> [u32; 2] {
    [icon[0] as u32, icon[1] as u32]
}

fn cit_models(models: &ItemModels, atlas: &GuiAtlas) -> CitModels {
    let mut made = CitModels::default();
    for (item, rule) in atlas.cit_icons.rules() {
        let mut names: Vec<&'static str> = if max_damage(item) > 0 {
            item_model(item, 0).into_iter().collect()
        } else {
            // The damage picks the model: the kinds of an item, and a splash potion.
            (0..16)
                .flat_map(|kind| [kind, kind | SPLASH_POTION])
                .chain(rule.ranges.iter().map(|range| range.min))
                .filter(|&damage| rule.matches(damage))
                .filter_map(|damage| item_model(item, damage))
                .collect()
        };
        match item {
            ITEM_BOW => names.extend(hand::BOW_PULLING_MODELS),
            hand::ITEM_FISHING_ROD => names.push(hand::ROD_CAST_MODEL),
            _ => {}
        }
        for name in names {
            let of_name = made.entry(name).or_default();
            if let Entry::Vacant(free) = of_name.entry(icon_corner(rule.icon))
                && let Some(model) =
                    models.held_with_icon(name, rule.icon, &atlas.image.rgba, atlas.image.width)
            {
                free.insert(model);
            }
        }
    }
    made
}

const SPLASH_POTION: i16 = 0x4000;
const ITEM_BANNER: u16 = 425;
const ITEM_COMPASS: u16 = 345;
const ITEM_CLOCK: u16 = 347;

fn frames(atlas: &GuiAtlas, stem: &str) -> Vec<[f32; 3]> {
    (0..)
        .map_while(|frame| atlas.icons.get(&frame_key(stem, frame)).copied())
        .collect()
}

fn shaded(color: u32, shade: f32) -> Color {
    let c = rgb(color);
    let channel = |c: f32| (c * shade).min(1.0);
    [channel(c[0]), channel(c[1]), channel(c[2]), 1.0]
}

fn banner_color(damage: i16) -> u32 {
    let [r, g, b] = dye_color((damage & 15) as u8);
    let byte = |channel: f32| (channel * 255.0).round() as u32;
    (byte(r) << 16) | (byte(g) << 8) | byte(b)
}

fn potion_color(damage: i16) -> u32 {
    match damage & 15 {
        1 => 0xcd5cab,
        2 => 0x7cafc6,
        3 => 0xe49a3a,
        4 => 0x4e9331,
        5 => 0xf82423,
        6 => 0x1f1fa1,
        8 => 0x484d48,
        9 => 0x932423,
        10 => 0x5a6c81,
        11 => 0x22ff4c,
        12 => 0x430a09,
        13 => 0x2e5299,
        14 => 0x7f8392,
        _ => WATER_BOTTLE,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleIcon {
    Icon([f32; 3]),
    Block,
}

impl ItemIcons {
    pub fn particle_icon(&self, item: u16, damage: i16) -> Option<ParticleIcon> {
        match self.models.get(item_model(item, damage)?)? {
            ItemModel::Flat(layers) => layers.first().map(|layer| ParticleIcon::Icon(layer.icon)),
            ItemModel::Block(_) => Some(ParticleIcon::Block),
        }
    }

    pub fn new(models: ItemModels, atlas: &GuiAtlas) -> Self {
        let cit_models = cit_models(&models, atlas);
        Self {
            models,
            grass: atlas.grass,
            foliage: atlas.foliage,
            compass: frames(atlas, "compass"),
            clock: frames(atlas, "clock"),
            turns: Turns::default(),
            banners: Arc::default(),
            skins: Arc::default(),
            icons: atlas.icons.clone(),
            cit: atlas.cit_icons.clone(),
            cit_models,
            block_models: OnceLock::new(),
        }
    }

    pub fn block_model(&self, state: BlockState) -> Option<HeldItem<'_>> {
        let models = self.block_models.get_or_init(|| {
            let Some(set) = mako_render::block_models::installed() else {
                return std::collections::HashMap::new();
            };
            let lookup = |name: &str| self.icons.get(name).copied();
            (0..4096u16)
                .filter_map(|raw| {
                    let state = BlockState(raw);
                    let model = set.resolve(state, [0; 3], |_, _, _| BlockState::AIR, || 0)?;
                    (!set.quads(model).is_empty()).then(|| (raw, set.held_model(model, &lookup)))
                })
                .collect()
        });
        Some(HeldItem {
            model: models.get(&state.0)?,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        })
    }

    pub fn with_skins(mut self, skins: Arc<Skins>) -> Self {
        self.skins = skins;
        self
    }

    pub fn set_needles(&self, compass: f32, clock: f32) {
        self.turns
            .compass
            .store(compass.to_bits(), Ordering::Relaxed);
        self.turns.clock.store(clock.to_bits(), Ordering::Relaxed);
    }

    pub fn set_shiny_potions(&self, on: bool) {
        self.turns.shiny_potions.store(on, Ordering::Relaxed);
    }

    fn shiny(&self, item: u16) -> bool {
        mako_mods::is_shiny_potion(item) && self.turns.shiny_potions.load(Ordering::Relaxed)
    }

    fn needle_icon(&self, item: u16, base: [f32; 3]) -> [f32; 3] {
        let (frames, turns, still) = match item {
            ITEM_COMPASS => (&self.compass, &self.turns.compass, "items/compass"),
            ITEM_CLOCK => (&self.clock, &self.turns.clock, "items/clock"),
            _ => return base,
        };
        if self.icons.get(still) != Some(&base) {
            return base;
        }
        let turn = f32::from_bits(turns.load(Ordering::Relaxed));
        frames
            .get(needles::frame(turn, frames.len()))
            .copied()
            .unwrap_or(base)
    }

    pub fn held(&self, worn: &Worn) -> Option<HeldItem<'_>> {
        let name = item_model(worn.item, worn.damage)?;
        self.held_named(name, worn)
    }

    pub fn held_named(&self, name: &str, worn: &Worn) -> Option<HeldItem<'_>> {
        let cit_model = self
            .cit
            .icon(worn.item, worn.damage)
            .and_then(|icon| self.cit_models.get(name)?.get(&icon_corner(icon)));
        let model = match cit_model {
            Some(model) => model,
            None => self.models.held(name)?,
        };
        let banner_shift = self.worn_banner_shift(worn);
        let mut tints = [[1.0; 4]; 5];
        for (layer, tint) in tints.iter_mut().enumerate() {
            let color = if banner_shift.is_some() {
                WHITE
            } else {
                self.tint_for(worn.item, worn.damage, worn.dye, layer as u8)
            };
            *tint = shaded(color, 1.0);
        }
        let uv_shift = banner_shift.unwrap_or_else(|| match self.models.get(name) {
            _ if cit_model.is_some() => [0.0; 2],
            Some(ItemModel::Flat(layers)) => layers.first().map_or([0.0; 2], |layer| {
                let icon = self.needle_icon(worn.item, layer.icon);
                [icon[0] - layer.icon[0], icon[1] - layer.icon[1]]
            }),
            _ => [0.0; 2],
        });
        Some(HeldItem {
            model,
            enchanted: worn.enchanted || self.shiny(worn.item),
            uv_shift,
            skull_skin: worn
                .skull_owner
                .as_deref()
                .and_then(|owner| self.skins.skull(owner)),
            tints,
        })
    }

    fn tint(&self, stack: &ItemStack, layer: u8) -> u32 {
        self.tint_for(stack.item, stack.damage, stack.dye, layer)
    }

    fn tint_for(&self, item: u16, damage: i16, dye: Option<u32>, layer: u8) -> u32 {
        match (item, layer) {
            (2, _) => self.grass,
            (18, _) => match damage & 3 {
                1 => SPRUCE_LEAVES,
                2 => BIRCH_LEAVES,
                _ => self.foliage,
            },
            (161, _) => self.foliage,
            (31, _) if damage != 0 => self.grass,
            (175, _) if matches!(damage, 2 | 3) => self.grass,
            (425, 0) => banner_color(damage),
            (106, _) => BASIC_FOLIAGE,
            (111, _) => LILY_PAD,
            (298..=301, 0) => dye.unwrap_or(LEATHER),
            (373, 0) => potion_color(damage),
            (SPAWN_EGG, 0 | 1) => egg_colour(damage, layer),
            (FIREWORK_STAR, 1) => dye.unwrap_or(FIREWORK_DEFAULT),
            _ => WHITE,
        }
    }

    fn banner_shift(&self, stack: &ItemStack) -> Option<[f32; 2]> {
        if stack.item != ITEM_BANNER {
            return None;
        }
        self.spec_shift(&BannerSpec::from_stack(stack))
    }

    fn worn_banner_shift(&self, worn: &Worn) -> Option<[f32; 2]> {
        if worn.item != ITEM_BANNER {
            return None;
        }
        self.spec_shift(&BannerSpec::from_worn(worn))
    }

    fn spec_shift(&self, spec: &BannerSpec) -> Option<[f32; 2]> {
        let slot = self.banners.lock().ok()?.lookup(spec)?;
        let (x, y) = banner_slot_origin(slot)?;
        Some([
            x as f32 - BANNER_TEXTURE_AT.0 as f32,
            y as f32 - BANNER_TEXTURE_AT.1 as f32,
        ])
    }

    pub fn banners(&self) -> Arc<Mutex<BannerSlots>> {
        Arc::clone(&self.banners)
    }

    pub fn draw(&self, ui: &mut Ui, x: f32, y: f32, stack: &ItemStack) {
        self.draw_lit(ui, x, y, stack, None);
    }

    /// Like `draw`, with fixed brightness for block faces: `(top, sides)` replaces the
    /// inventory lighting (the Achievements map lights its icons differently).
    pub fn draw_lit(
        &self,
        ui: &mut Ui,
        x: f32,
        y: f32,
        stack: &ItemStack,
        faces: Option<(f32, f32)>,
    ) {
        let Some(model) = item_model(stack.item, stack.damage).and_then(|n| self.models.get(n))
        else {
            return;
        };
        let glint = stack.glints() || self.shiny(stack.item);
        match model {
            ItemModel::Flat(layers) => {
                let cit_icon = self.cit.icon(stack.item, stack.damage);
                let src = |index: usize, layer: &Layer| {
                    let icon = if index == 0 {
                        cit_icon.unwrap_or_else(|| self.needle_icon(stack.item, layer.icon))
                    } else {
                        self.needle_icon(stack.item, layer.icon)
                    };
                    [icon[0], icon[1], icon[2], icon[2]]
                };
                for (index, layer) in layers.iter().enumerate() {
                    let color = shaded(self.tint(stack, layer.tint), 1.0);
                    ui.sprite(x, y, ICON as f32, ICON as f32, src(index, layer), color);
                }
                // The client shines every layer over the whole item: a potion twice.
                if glint && let Some(first) = layers.first() {
                    let second = layers
                        .get(1)
                        .map_or_else(|| src(0, first), |layer| src(1, layer));
                    let masks = [src(0, first), second];
                    for (index, layer) in layers.iter().enumerate() {
                        ui.glint_sprite(x, y, ICON as f32, ICON as f32, masks, src(index, layer));
                    }
                }
            }
            ItemModel::Block(quads) => {
                let shift = stack
                    .skull_owner
                    .as_deref()
                    .and_then(|owner| self.skins.skull(owner))
                    .map(skull_gui_uv_shift)
                    .or_else(|| self.banner_shift(stack));
                for quad in quads {
                    let tint = if quad.tinted && shift.is_none() {
                        self.tint(stack, 0)
                    } else {
                        WHITE
                    };
                    let mut uv = quad.uv;
                    if let Some([dx, dy]) = shift {
                        for corner in &mut uv {
                            corner[0] += dx;
                            corner[1] += dy;
                        }
                    }
                    let shade =
                        faces.map_or(
                            quad.shade,
                            |(top, sides)| {
                                if quad.shade >= 0.999 { top } else { sides }
                            },
                        );
                    ui.quad(x, y, &quad.pos, &uv, shaded(tint, shade));
                    if glint {
                        ui.glint_quad(x, y, &quad.pos, &uv);
                    }
                }
            }
        }
    }

    pub fn draw_overlay(&self, ui: &mut Ui, font: &BitmapFont, x: f32, y: f32, stack: &ItemStack) {
        if stack.count != 1 {
            let mut buf = [0u8; 12];
            let text = format_count(i32::from(stack.count), &mut buf);
            let color = if stack.count < 1 { COUNT_RED } else { WHITE };
            font.draw(ui, x + 17.0 - font.width(text), y + 9.0, text, rgb(color));
        }
        if let Some(worn) = durability(stack.item, stack.damage) {
            draw_durability_bar(ui, x, y, worn);
        }
    }
}

pub fn draw_durability_bar(ui: &mut Ui, x: f32, y: f32, worn: f64) {
    let worn = worn.clamp(0.0, 1.0);
    let filled = (13.0 - worn * 13.0).round().clamp(0.0, 13.0) as f32;
    let health = (255.0 - worn * 255.0).round() as i32;
    let dark = [
        ((255 - health) / 4).clamp(0, 255) as f32 / 255.0,
        0.25,
        0.0,
        1.0,
    ];
    let bar = [
        (255 - health).clamp(0, 255) as f32 / 255.0,
        health.clamp(0, 255) as f32 / 255.0,
        0.0,
        1.0,
    ];
    ui.rect(x + 2.0, y + 13.0, 13.0, 2.0, rgb(0), 0.0);
    ui.rect(x + 2.0, y + 13.0, 12.0, 1.0, dark, 0.0);
    ui.rect(x + 2.0, y + 13.0, filled, 1.0, bar, 0.0);
}

fn format_count(count: i32, buf: &mut [u8; 12]) -> &str {
    let negative = count < 0;
    let mut n = count.unsigned_abs();
    let mut at = buf.len();
    loop {
        at -= 1;
        buf[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if negative {
        at -= 1;
        buf[at] = b'-';
    }
    std::str::from_utf8(&buf[at..]).unwrap_or("?")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_format_without_allocating() {
        let mut buf = [0u8; 12];
        assert_eq!(format_count(64, &mut buf), "64");
        assert_eq!(format_count(0, &mut buf), "0");
        assert_eq!(format_count(-128, &mut buf), "-128");
        assert_eq!(format_count(i32::MIN, &mut buf), "-2147483648");
    }

    #[test]
    fn shiny_potions_only_affect_potions_when_on() {
        let icons = ItemIcons::default();
        assert!(!icons.shiny(373));
        icons.set_shiny_potions(true);
        assert!(icons.shiny(373));
        assert!(!icons.shiny(276));
        assert!(icons.clone().shiny(373));
    }

    #[test]
    fn a_tinted_top_takes_more_than_full_light_before_it_is_cut() {
        let green = shaded(0x64c832, 1.31);
        assert!((green[0] - 100.0 / 255.0 * 1.31).abs() < 1e-6, "{green:?}");
        assert_eq!(green[1], 1.0);
        assert_eq!(shaded(WHITE, 1.31), [1.0; 4]);
    }

    #[test]
    fn only_the_games_needle_picture_turns() {
        let (still, other, frame) = ([1.0, 1.0, 16.0], [19.0, 1.0, 16.0], [37.0, 1.0, 16.0]);
        let icons = ItemIcons {
            compass: vec![frame],
            icons: [("items/compass".to_string(), still)].into(),
            ..ItemIcons::default()
        };
        assert_eq!(icons.needle_icon(ITEM_COMPASS, still), frame);
        assert_eq!(icons.needle_icon(ITEM_COMPASS, other), other);
    }

    #[test]
    fn tints_follow_item_kind() {
        let icons = ItemIcons {
            models: ItemModels::default(),
            grass: 0x123456,
            foliage: 0x654321,
            ..ItemIcons::default()
        };
        assert_eq!(icons.tint(&ItemStack::new(2, 1, 0), 0), 0x123456);
        assert_eq!(icons.tint(&ItemStack::new(18, 1, 1), 0), SPRUCE_LEAVES);
        assert_eq!(icons.tint(&ItemStack::new(18, 1, 4), 0), 0x654321);
        assert_eq!(icons.tint(&ItemStack::new(31, 1, 0), 0), WHITE);
        assert_eq!(icons.tint(&ItemStack::new(31, 1, 1), 0), 0x123456);
        assert_eq!(icons.tint(&ItemStack::new(298, 1, 0), 0), LEATHER);
        assert_eq!(icons.tint(&ItemStack::new(298, 1, 0), 1), WHITE);
        assert_eq!(icons.tint(&ItemStack::new(373, 1, 16421), 0), 0xf82423);
        assert_eq!(icons.tint(&ItemStack::new(373, 1, 0), 1), WHITE);
        assert_eq!(icons.tint(&ItemStack::new(1, 1, 0), 0), WHITE);
    }

    #[test]
    fn spawn_eggs_and_firework_stars_are_tinted() {
        let icons = ItemIcons::default();
        let pig = ItemStack::new(383, 1, 90);
        assert_eq!(icons.tint(&pig, 0), 0xf0a5a2);
        assert_eq!(icons.tint(&pig, 1), 0xdb635f);
        assert_eq!(icons.tint(&ItemStack::new(383, 1, 9999), 0), WHITE);
        let mut star = ItemStack::new(402, 1, 0);
        assert_eq!(icons.tint(&star, 1), FIREWORK_DEFAULT);
        star.dye = Some(0x123456);
        assert_eq!(icons.tint(&star, 1), 0x123456);
        assert_eq!(icons.tint(&star, 0), WHITE);
        let mut dyed = ItemStack::new(299, 1, 0);
        dyed.dye = Some(0x3c44aa);
        assert_eq!(icons.tint(&dyed, 0), 0x3c44aa);
        assert_eq!(icons.tint(&dyed, 1), WHITE);
    }

    #[test]
    fn unknown_items_draw_nothing() {
        let icons = ItemIcons::default();
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        icons.draw(&mut ui, 0.0, 0.0, &ItemStack::new(1, 1, 0));
        let font = BitmapFont::from_atlas(&[]);
        icons.draw_overlay(&mut ui, &font, 0.0, 0.0, &ItemStack::new(276, 1, 500));
        icons.draw_overlay(&mut ui, &font, 0.0, 0.0, &ItemStack::new(1, 64, 0));
    }

    #[test]
    #[ignore]
    fn real_jar_has_a_model_for_every_table_entry() {
        let mut jar = mako_assets::MinecraftDir::locate()
            .unwrap()
            .version("1.8.9")
            .unwrap();
        let atlas = jar.gui_atlas().unwrap();
        let models = jar.item_models(&atlas.icons, &atlas.image.rgba, atlas.image.width);
        let entity_rendered = [
            "chest",
            "trapped_chest",
            "ender_chest",
            "banner",
            "skull_skeleton",
            "skull_wither",
            "skull_zombie",
            "skull_char",
            "skull_creeper",
        ];
        let mut missing = Vec::new();
        let mut checked = 0;
        for id in 0..2300u16 {
            for damage in 0..16 {
                let Some(name) = item_model(id, damage) else {
                    continue;
                };
                checked += 1;
                if models.get(name).is_none() && !entity_rendered.contains(&name) {
                    missing.push(format!("{id}:{damage} {name}"));
                }
            }
        }
        assert!(checked > 400, "{checked}");
        assert!(missing.is_empty(), "no model for {missing:?}");
        for name in ["stone", "grass", "oak_fence", "oak_stairs"] {
            assert!(matches!(models.get(name), Some(ItemModel::Block(q)) if !q.is_empty()));
        }
        for name in ["diamond_sword", "torch", "bottle_splash", "leather_helmet"] {
            assert!(matches!(models.get(name), Some(ItemModel::Flat(l)) if !l.is_empty()));
        }
        println!("{} icons, {} models", atlas.icons.len(), models.len());
    }

    #[test]
    fn a_dropped_item_takes_a_cit_picture_of_any_size() {
        const EDGE: u32 = 256;
        let base = [1.0, 1.0, 16.0];
        let worn_out = [100.0, 100.0, 128.0];
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("versions/test");
        std::fs::create_dir_all(&folder).unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(folder.join("test.jar")).unwrap());
        for name in ["diamond_helmet", "bow", "bow_pulling_0"] {
            let path = format!("assets/minecraft/models/item/{name}.json");
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            let json = r#"{"parent":"builtin/generated","textures":{"layer0":"items/base"}}"#;
            std::io::Write::write_all(&mut zip, json.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let mut jar = mako_assets::MinecraftDir::at(dir.path())
            .version("test")
            .unwrap();
        let rule = |ranges| mako_assets::CitIconRule {
            mask: None,
            ranges,
            icon: worn_out,
        };
        let atlas = GuiAtlas {
            image: mako_assets::Image {
                width: EDGE,
                height: EDGE,
                rgba: vec![255; (EDGE * EDGE * 4) as usize],
            },
            icons: [("items/base".to_string(), base)].into(),
            cit_icons: [
                (
                    310,
                    rule(vec![mako_assets::DamageRange { min: 73, max: 185 }]),
                ),
                (ITEM_BOW, rule(Vec::new())),
            ]
            .into_iter()
            .collect(),
            grass: 0,
            foliage: 0,
        };
        let models = jar.item_models(&atlas.icons, &atlas.image.rgba, EDGE);
        let icons = ItemIcons::new(models, &atlas);
        let shows = |held: HeldItem<'_>, [x, y, side]: [f32; 3]| {
            assert!(!held.model.quads.is_empty());
            held.model.quads.iter().flat_map(|quad| quad.uv).all(|uv| {
                let (u, v) = (uv[0] + held.uv_shift[0], uv[1] + held.uv_shift[1]);
                (x..=x + side).contains(&u) && (y..=y + side).contains(&v)
            })
        };
        let helmet = |damage| Worn {
            damage,
            ..Worn::plain(310)
        };
        assert!(shows(icons.held(&helmet(0)).unwrap(), base));
        assert!(shows(icons.held(&helmet(100)).unwrap(), worn_out));
        assert!(shows(icons.held(&helmet(300)).unwrap(), base));
        let bow = Worn::plain(ITEM_BOW);
        assert!(shows(
            icons.held_named("bow_pulling_0", &bow).unwrap(),
            worn_out
        ));
    }
}
