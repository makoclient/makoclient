use std::collections::HashMap;

use serde_json::{Value, json};

use crate::client_atlas::ClientAtlas;
use crate::items::{
    Builtin, HeldModel, HeldQuad, ItemDisplay, ItemModel, ItemModels, bake_element,
    bake_held_element,
};
use crate::paint_order::back_to_front;
use crate::{GUI_ATLAS_HEIGHT, GUI_ATLAS_SIZE, Image, VersionJar, decode_png};

const TEXTURES: &str = "assets/minecraft/textures/";
const SPAN: f32 = 64.0;
const COPY_ROWS: u32 = 32;
const SKULL_SCALE: f32 = 2.0;
const BANNER_SCALE: f32 = 2.0 / 3.0;

#[derive(Debug, Clone, Copy)]
struct Slot {
    key: &'static str,
    path: &'static str,
    at: (u32, u32),
    rows: u32,
}

pub const SIGN_TEXTURE_AT: (u32, u32) = (0, 448);
pub const BANNER_TEXTURE_AT: (u32, u32) = (192, 384);
pub const SKULL_TEXTURE_AT: (u32, u32) = (192, 304);

const SLOTS: [Slot; 10] = [
    Slot {
        key: "tile_chest",
        path: "entity/chest/normal.png",
        at: (0, 384),
        rows: 64,
    },
    Slot {
        key: "tile_trapped",
        path: "entity/chest/trapped.png",
        at: (64, 384),
        rows: 64,
    },
    Slot {
        key: "tile_ender",
        path: "entity/chest/ender.png",
        at: (128, 384),
        rows: 64,
    },
    Slot {
        key: "tile_banner",
        path: "entity/banner_base.png",
        at: BANNER_TEXTURE_AT,
        rows: 64,
    },
    Slot {
        key: "tile_skeleton",
        path: "entity/skeleton/skeleton.png",
        at: (128, 272),
        rows: COPY_ROWS,
    },
    Slot {
        key: "tile_wither",
        path: "entity/skeleton/wither_skeleton.png",
        at: (128, 304),
        rows: COPY_ROWS,
    },
    Slot {
        key: "tile_zombie",
        path: "entity/zombie/zombie.png",
        at: (128, 336),
        rows: COPY_ROWS,
    },
    Slot {
        key: "tile_creeper",
        path: "entity/creeper/creeper.png",
        at: (192, 272),
        rows: COPY_ROWS,
    },
    Slot {
        key: "tile_char",
        path: "entity/steve.png",
        at: SKULL_TEXTURE_AT,
        rows: COPY_ROWS,
    },
    Slot {
        key: "tile_sign",
        path: "entity/sign.png",
        at: SIGN_TEXTURE_AT,
        rows: COPY_ROWS,
    },
];

fn paste(rgba: &mut [u8], image: &Image, slot: Slot) -> bool {
    let size = GUI_ATLAS_SIZE as usize;
    let scale = image.width / 64;
    if rgba.len() != size * GUI_ATLAS_HEIGHT as usize * 4
        || scale == 0
        || image.width != 64 * scale
        || image.height < slot.rows * scale
        || image.rgba.len() != (image.width * image.height * 4) as usize
    {
        return false;
    }
    for y in 0..slot.rows {
        for x in 0..64 {
            let src = (((y * scale) * image.width + x * scale) * 4) as usize;
            let dst = (((slot.at.1 + y) * GUI_ATLAS_SIZE + slot.at.0 + x) * 4) as usize;
            rgba[dst..dst + 4].copy_from_slice(&image.rgba[src..src + 4]);
        }
    }
    true
}

/// Degrees that the cloth of a banner leans when no wind blows.
const CLOTH_LEAN: f32 = 0.45;

struct Part {
    texture: &'static str,
    origin: [f32; 3],
    size: [f32; 3],
    offset: [f32; 2],
    grow: f32,
    tinted: bool,
    scale: f32,
    turned: bool,
    hangs: bool,
    latched: bool,
}

fn element(part: &Part) -> Value {
    let [ox, oy, oz] = part.origin;
    let [dx, dy, dz] = part.size;
    let [tu, tv] = part.offset;
    let g = part.grow;
    let k = part.scale;
    let grow = |v: f32| 8.0 + (v - 8.0) * k;
    let from = [
        grow(ox - g),
        grow(16.0 - (oy + dy) - g),
        grow(16.0 - (oz + dz) - g),
    ];
    let to = [grow(ox + dx + g), grow(16.0 - oy + g), grow(16.0 - oz + g)];
    let rect = |x: f32, y: f32, w: f32, h: f32| {
        let k = 16.0 / SPAN;
        json!([x * k, y * k, (x + w) * k, (y + h) * k])
    };
    let (from, to) = if part.turned {
        (
            [16.0 - to[0], from[1], 16.0 - to[2]],
            [16.0 - from[0], to[1], 16.0 - from[2]],
        )
    } else {
        (from, to)
    };
    let face = |uv: Value| {
        let mut spec = json!({ "texture": "#t", "uv": uv });
        if part.tinted {
            spec["tintindex"] = json!(0);
        }
        spec
    };
    let mut sides = [
        rect(tu + dz, tv + dz, dx, dy),
        rect(tu + dz + dx + dz, tv + dz, dx, dy),
        rect(tu + dz + dx, tv + dz, dz, dy),
        rect(tu, tv + dz, dz, dy),
    ];
    if part.turned {
        sides.swap(0, 1);
        sides.swap(2, 3);
    }
    let [south, north, east, west] = sides;
    let cap = |uv: Value| {
        let mut spec = face(uv);
        if part.turned {
            spec["rotation"] = json!(180);
        }
        spec
    };
    let mut element = json!({
        "from": from,
        "to": to,
        "faces": {
            "south": face(south),
            "north": face(north),
            "east": face(east),
            "west": face(west),
            "up": cap(rect(tu + dz, tv, dx, dz)),
            // The client draws the bottom of a box upside down.
            "down": cap(rect(tu + dz + dx, tv + dz, dx, -dz)),
        }
    });
    if part.hangs {
        // The cloth of a banner leans on its upper edge.
        element["rotation"] = json!({
            "origin": [8.0, grow(16.0 - oy), 8.0],
            "axis": "x",
            "angle": CLOTH_LEAN,
        });
    }
    element
}

fn chest_parts(texture: &'static str) -> Vec<Part> {
    let part = |origin, size, offset| Part {
        texture,
        origin,
        size,
        offset,
        grow: 0.0,
        tinted: false,
        scale: 1.0,
        turned: false,
        hangs: false,
        latched: true,
    };
    vec![
        part([1.0, 2.0, 1.0], [14.0, 5.0, 14.0], [0.0, 0.0]),
        part([7.0, 5.0, 0.0], [2.0, 4.0, 1.0], [0.0, 0.0]),
        part([1.0, 6.0, 1.0], [14.0, 10.0, 14.0], [0.0, 19.0]),
    ]
}

fn skull_parts(texture: &'static str, hat: bool) -> Vec<Part> {
    let mut parts = vec![Part {
        texture,
        origin: [4.0, 4.0, 4.0],
        size: [8.0, 8.0, 8.0],
        offset: [0.0, 0.0],
        grow: 0.0,
        tinted: false,
        scale: SKULL_SCALE,
        turned: false,
        hangs: false,
        latched: false,
    }];
    if hat {
        parts.push(Part {
            texture,
            origin: [4.0, 4.0, 4.0],
            size: [8.0, 8.0, 8.0],
            offset: [32.0, 0.0],
            grow: 0.25,
            tinted: false,
            scale: SKULL_SCALE,
            turned: false,
            hangs: false,
            latched: false,
        });
    }
    parts
}

fn banner_parts() -> Vec<Part> {
    let part = |origin, size, offset, cloth| Part {
        texture: "tile_banner",
        origin,
        size,
        offset,
        grow: 0.0,
        tinted: cloth,
        scale: BANNER_SCALE,
        turned: true,
        hangs: cloth,
        latched: false,
    };
    vec![
        part([-2.0, -24.0, 6.0], [20.0, 40.0, 1.0], [0.0, 0.0], true),
        part([-2.0, -24.0, 7.0], [20.0, 2.0, 2.0], [0.0, 42.0], false),
        part([7.0, -22.0, 7.0], [2.0, 42.0, 2.0], [44.0, 0.0], false),
    ]
}

fn merged_display(models: &[Value]) -> Value {
    let mut display = serde_json::Map::new();
    for key in ["gui", "thirdperson", "firstperson"] {
        let found = models
            .iter()
            .find_map(|model| model.get("display")?.get(key));
        if let Some(found) = found {
            display.insert(key.to_string(), found.clone());
        }
    }
    display
        .entry("thirdperson")
        .or_insert_with(|| json!({"rotation": [-13.99545, -133.21918, 165.56724], "translation": [0, 1.5, -2.5], "scale": [0.375, 0.375, 0.375]}));
    display.entry("firstperson").or_insert_with(
        || json!({"rotation": [0, -135, 25], "translation": [0, 4, 2], "scale": [0.4, 0.4, 0.4]}),
    );
    Value::Object(display)
}

fn bake(
    name: &str,
    parts: &[Part],
    display: &Value,
    icons: &HashMap<String, [f32; 3]>,
) -> Option<(ItemModel, HeldModel)> {
    let skull = name.starts_with("skull_");
    let transform = ItemDisplay::from_json(display.get("gui"));
    let mut gui = Vec::new();
    let mut held: Vec<HeldQuad> = Vec::new();
    for part in parts {
        let textures = HashMap::from([("t".to_string(), part.texture.to_string())]);
        let element = element(part);
        // The client turns what it draws with code around, unlike the models of hands here.
        let shown = if part.latched {
            self::element(&Part {
                turned: true,
                ..*part
            })
        } else {
            element.clone()
        };
        bake_element(&shown, &textures, icons, &transform, None, &mut gui);
        bake_held_element(
            &element,
            &textures,
            icons,
            &ClientAtlas::default(),
            &mut held,
        );
    }
    if gui.is_empty() || held.is_empty() {
        return None;
    }
    let builtin = if skull {
        Builtin::Skull
    } else if parts.iter().any(|part| part.turned) {
        Builtin::Banner
    } else {
        Builtin::Chest
    };
    if skull {
        // The client draws both sides of the faces of a skull, lit the same.
        let insides: Vec<_> = held.iter().map(HeldQuad::flipped).collect();
        held.extend(insides);
    }
    Some((
        ItemModel::Block(back_to_front(&gui)),
        HeldModel {
            quads: held,
            block: true,
            builtin,
            third_person: ItemDisplay::from_json(display.get("thirdperson")),
            first_person: ItemDisplay::from_json(display.get("firstperson")),
            head: ItemDisplay::from_json(display.get("head")),
        },
    ))
}

impl VersionJar {
    fn item_display(&mut self, name: &str) -> Value {
        let mut models = Vec::new();
        let mut path = format!("item/{name}");
        while models.len() < 4 {
            let Some(model) = self
                .read(&format!("assets/minecraft/models/{path}.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            else {
                break;
            };
            let parent = model
                .get("parent")
                .and_then(Value::as_str)
                .map(|parent| parent.trim_start_matches("minecraft:").to_string());
            models.push(model);
            match parent {
                Some(parent) if !parent.contains("..") => path = parent,
                _ => break,
            }
        }
        merged_display(&models)
    }

    pub fn tile_item_models(&mut self, atlas: &mut [u8], models: &mut ItemModels) -> usize {
        let mut icons: HashMap<String, [f32; 3]> = HashMap::new();
        for slot in SLOTS {
            let loaded = self
                .read(&format!("{TEXTURES}{}", slot.path))
                .and_then(|bytes| decode_png(&bytes));
            match loaded {
                Ok(image) if paste(atlas, &image, slot) => {
                    icons.insert(
                        slot.key.to_string(),
                        [slot.at.0 as f32, slot.at.1 as f32, SPAN],
                    );
                }
                Ok(_) => log::warn!("tile item texture {} has an unexpected size", slot.path),
                Err(error) => log::warn!("cannot load tile item texture {}: {error}", slot.path),
            }
        }
        let items: [(&str, Vec<Part>); 9] = [
            ("chest", chest_parts("tile_chest")),
            ("trapped_chest", chest_parts("tile_trapped")),
            ("ender_chest", chest_parts("tile_ender")),
            ("banner", banner_parts()),
            ("skull_skeleton", skull_parts("tile_skeleton", false)),
            ("skull_wither", skull_parts("tile_wither", false)),
            ("skull_zombie", skull_parts("tile_zombie", false)),
            ("skull_creeper", skull_parts("tile_creeper", false)),
            ("skull_char", skull_parts("tile_char", true)),
        ];
        let mut added = 0;
        for (name, parts) in items {
            let display = self.item_display(name);
            if let Some((model, held)) = bake(name, &parts, &display, &icons) {
                models.insert(name, model, held);
                added += 1;
            }
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icons() -> HashMap<String, [f32; 3]> {
        SLOTS
            .iter()
            .map(|s| (s.key.to_string(), [s.at.0 as f32, s.at.1 as f32, SPAN]))
            .collect()
    }

    #[test]
    fn slots_fit_the_atlas_without_overlap() {
        for (i, a) in SLOTS.iter().enumerate() {
            assert!(a.at.0 + 64 <= 256 && a.at.1 + a.rows <= 512, "{}", a.key);
            assert!(a.at.1 >= 272, "{}", a.key);
            for b in &SLOTS[i + 1..] {
                let apart = a.at.0 + 64 <= b.at.0
                    || b.at.0 + 64 <= a.at.0
                    || a.at.1 + a.rows <= b.at.1
                    || b.at.1 + b.rows <= a.at.1;
                assert!(apart, "{} overlaps {}", a.key, b.key);
            }
        }
    }

    #[test]
    fn chest_bakes_for_gui_and_hand_with_uvs_inside_its_slot() {
        let (model, held) = bake(
            "chest",
            &chest_parts("tile_chest"),
            &merged_display(&[]),
            &icons(),
        )
        .unwrap();
        let ItemModel::Block(quads) = model else {
            panic!("expected a block model");
        };
        assert!(quads.len() >= 6);
        for quad in &quads {
            for uv in quad.uv {
                assert!((0.0..=64.0).contains(&uv[0]) && (384.0..=448.0).contains(&uv[1]));
            }
        }
        assert_eq!(held.quads.len(), 18);
        assert!(held.block && held.builtin == Builtin::Chest);
    }

    #[test]
    fn display_comes_from_the_parent_and_falls_back_to_a_block_in_hand() {
        let item =
            json!({"parent": "builtin/entity", "display": {"gui": {"scale": [0.5, 0.5, 0.5]}}});
        let parent = json!({"display": {"thirdperson": {"scale": [0.2, 0.2, 0.2]}}});
        let both = merged_display(&[item.clone(), parent]);
        assert_eq!(both["thirdperson"]["scale"][0], 0.2);
        assert_eq!(both["gui"]["scale"][0], 0.5);
        let bare = merged_display(&[item]);
        let held = ItemDisplay::from_json(bare.get("thirdperson"));
        assert_eq!(held.scale, [0.375; 3]);
    }

    #[test]
    fn banner_flag_is_tinted_and_bar_is_not() {
        let (_, held) = bake("banner", &banner_parts(), &merged_display(&[]), &icons()).unwrap();
        assert_eq!(held.quads.iter().filter(|q| q.tint != 255).count(), 6);
        assert_eq!(held.quads.len(), 18);
        assert_eq!(held.builtin, Builtin::Banner);
    }

    #[test]
    fn banner_item_stands_on_its_pole_with_the_cloth_in_front() {
        let (model, held) =
            bake("banner", &banner_parts(), &merged_display(&[]), &icons()).unwrap();
        let corners = || held.quads.iter().flat_map(|q| q.corners);
        let low = corners().map(|c| c[1]).fold(f32::INFINITY, f32::min);
        let high = corners().map(|c| c[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!(low.abs() < 1e-4, "{low}");
        assert!((high - 11.0 / 6.0).abs() < 1e-3, "{high}");
        let front = corners().map(|c| c[2]).fold(f32::INFINITY, f32::min);
        assert!((front - 5.0 / 12.0).abs() < 0.02, "{front}");
        assert!(matches!(model, ItemModel::Block(_)));
    }

    #[test]
    fn human_skull_has_a_hat_layer() {
        let plain = bake(
            "skull_skeleton",
            &skull_parts("tile_skeleton", false),
            &merged_display(&[]),
            &icons(),
        )
        .unwrap();
        let human = bake(
            "skull_char",
            &skull_parts("tile_char", true),
            &merged_display(&[]),
            &icons(),
        )
        .unwrap();
        assert_eq!(plain.1.quads.len(), 6 * 2);
        assert_eq!(human.1.quads.len(), 12 * 2);
    }

    #[test]
    fn larger_textures_are_sampled_down_into_the_sign_slot() {
        let slot = SLOTS[9];
        assert_eq!(slot.at, SIGN_TEXTURE_AT);
        let mut atlas = vec![0u8; (GUI_ATLAS_SIZE * GUI_ATLAS_HEIGHT * 4) as usize];
        let mut rgba = vec![0u8; 128 * 64 * 4];
        rgba[(2 * 128 + 4) * 4] = 5;
        rgba[(2 * 128 + 5) * 4] = 99;
        let big = Image {
            width: 128,
            height: 64,
            rgba,
        };
        assert!(paste(&mut atlas, &big, slot));
        let at = (((slot.at.1 + 1) * GUI_ATLAS_SIZE + slot.at.0 + 2) * 4) as usize;
        assert_eq!(atlas[at], 5);
        assert_eq!(atlas[at + 4], 0);
        let tall = Image {
            width: 128,
            height: 32,
            rgba: vec![0; 128 * 32 * 4],
        };
        assert!(!paste(&mut atlas, &tall, slot));
    }

    #[test]
    fn pasting_rejects_wrong_sizes_and_copies_rows() {
        let slot = SLOTS[4];
        let mut atlas = vec![0u8; (GUI_ATLAS_SIZE * GUI_ATLAS_HEIGHT * 4) as usize];
        let small = Image {
            width: 16,
            height: 16,
            rgba: vec![9; 16 * 16 * 4],
        };
        assert!(!paste(&mut atlas, &small, slot));
        let full = Image {
            width: 64,
            height: 64,
            rgba: vec![7; 64 * 64 * 4],
        };
        assert!(paste(&mut atlas, &full, slot));
        let at = ((slot.at.1 * GUI_ATLAS_SIZE + slot.at.0) * 4) as usize;
        assert_eq!(atlas[at], 7);
        let below = (((slot.at.1 + slot.rows) * GUI_ATLAS_SIZE + slot.at.0) * 4) as usize;
        assert_eq!(atlas[below], 0);
        assert!(!paste(&mut [0u8; 4], &full, slot));
    }
}
