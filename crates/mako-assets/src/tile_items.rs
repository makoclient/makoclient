use std::collections::HashMap;

use serde_json::{Value, json};

use crate::items::{
    GuiQuad, HeldModel, HeldQuad, ItemDisplay, ItemModel, ItemModels, bake_element,
    bake_held_element,
};
use crate::{GUI_ATLAS_HEIGHT, GUI_ATLAS_SIZE, Image, VersionJar, decode_png};

const TEXTURES: &str = "assets/minecraft/textures/";
const SPAN: f32 = 64.0;
const COPY_ROWS: u32 = 32;
const SKULL_SCALE: f32 = 2.0;
const SKULL_GUI_SCALE: f32 = 0.75;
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

struct Part {
    texture: &'static str,
    origin: [f32; 3],
    size: [f32; 3],
    offset: [f32; 2],
    grow: f32,
    tinted: bool,
    scale: f32,
    turned: bool,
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
    let cap = |x: f32, y: f32| {
        let mut spec = face(rect(x, y, dx, dz));
        if part.turned {
            spec["rotation"] = json!(180);
        }
        spec
    };
    json!({
        "from": from,
        "to": to,
        "faces": {
            "south": face(south),
            "north": face(north),
            "east": face(east),
            "west": face(west),
            "up": cap(tu + dz, tv),
            "down": cap(tu + dz + dx, tv),
        }
    })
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
    };
    vec![
        part([1.0, 6.0, 1.0], [14.0, 10.0, 14.0], [0.0, 19.0]),
        part([1.0, 2.0, 1.0], [14.0, 5.0, 14.0], [0.0, 0.0]),
        part([7.0, 5.0, 0.0], [2.0, 4.0, 1.0], [0.0, 0.0]),
    ]
}

fn skull_parts(texture: &'static str, hat: bool) -> Vec<Part> {
    let mut parts = vec![Part {
        texture,
        origin: [4.0, 0.0, 4.0],
        size: [8.0, 8.0, 8.0],
        offset: [0.0, 0.0],
        grow: 0.0,
        tinted: false,
        scale: SKULL_SCALE,
        turned: false,
    }];
    if hat {
        parts.push(Part {
            texture,
            origin: [4.0, 0.0, 4.0],
            size: [8.0, 8.0, 8.0],
            offset: [32.0, 0.0],
            grow: 0.25,
            tinted: false,
            scale: SKULL_SCALE,
            turned: false,
        });
    }
    parts
}

fn banner_parts() -> Vec<Part> {
    let part = |origin, size, offset, tinted| Part {
        texture: "tile_banner",
        origin,
        size,
        offset,
        grow: 0.0,
        tinted,
        scale: BANNER_SCALE,
        turned: true,
    };
    vec![
        part([-2.0, -24.0, 6.0], [20.0, 40.0, 1.0], [0.0, 0.0], true),
        part([-2.0, -24.0, 7.0], [20.0, 2.0, 2.0], [0.0, 42.0], false),
        part([7.0, -22.0, 7.0], [2.0, 42.0, 2.0], [44.0, 0.0], false),
    ]
}

fn block_display() -> Value {
    json!({})
}

fn bake(
    parts: &[Part],
    display: &Value,
    icons: &HashMap<String, [f32; 2]>,
) -> Option<(ItemModel, HeldModel)> {
    let transform = ItemDisplay::from_json(display.get("gui"));
    let mut gui: Vec<(GuiQuad, f32)> = Vec::new();
    let mut held: Vec<HeldQuad> = Vec::new();
    for part in parts {
        let textures = HashMap::from([("t".to_string(), part.texture.to_string())]);
        let element = element(part);
        bake_element(&element, &textures, icons, &transform, SPAN, &mut gui);
        bake_held_element(&element, &textures, icons, SPAN, &mut held);
    }
    if gui.is_empty() || held.is_empty() {
        return None;
    }
    let frame_turned = parts.iter().any(|part| part.turned);
    gui.sort_by(|a, b| a.1.total_cmp(&b.1));
    Some((
        ItemModel::Block(gui.into_iter().map(|(q, _)| q).collect()),
        HeldModel {
            quads: held,
            block: true,
            frame_turned,
            third_person: ItemDisplay::from_json(display.get("thirdperson")),
            first_person: ItemDisplay::from_json(display.get("firstperson")),
        },
    ))
}

impl VersionJar {
    fn item_display(&mut self, name: &str) -> Value {
        let path = format!("assets/minecraft/models/item/{name}.json");
        self.read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|json| json.get("display").cloned())
            .filter(|display| display.get("gui").is_some())
            .map(|mut display| {
                if name.starts_with("skull_") {
                    let scale = SKULL_GUI_SCALE;
                    display["gui"]["scale"] = json!([scale, scale, scale]);
                    display["gui"]["translation"] = json!([0.0, -4.0 * scale, 0.0]);
                }
                display
            })
            .unwrap_or_else(block_display)
    }

    pub fn tile_item_models(&mut self, atlas: &mut [u8], models: &mut ItemModels) -> usize {
        let mut icons: HashMap<String, [f32; 2]> = HashMap::new();
        for slot in SLOTS {
            let loaded = self
                .read(&format!("{TEXTURES}{}", slot.path))
                .and_then(|bytes| decode_png(&bytes));
            match loaded {
                Ok(image) if paste(atlas, &image, slot) => {
                    icons.insert(slot.key.to_string(), [slot.at.0 as f32, slot.at.1 as f32]);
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
            if let Some((model, held)) = bake(&parts, &display, &icons) {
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

    fn icons() -> HashMap<String, [f32; 2]> {
        SLOTS
            .iter()
            .map(|s| (s.key.to_string(), [s.at.0 as f32, s.at.1 as f32]))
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
        let (model, held) = bake(&chest_parts("tile_chest"), &block_display(), &icons()).unwrap();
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
        assert!(held.block && !held.frame_turned);
    }

    #[test]
    fn banner_flag_is_tinted_and_bar_is_not() {
        let (_, held) = bake(&banner_parts(), &block_display(), &icons()).unwrap();
        assert_eq!(held.quads.iter().filter(|q| q.tint != 255).count(), 6);
        assert_eq!(held.quads.len(), 18);
        assert!(held.frame_turned);
    }

    #[test]
    fn banner_item_stands_on_its_pole_with_the_cloth_in_front() {
        let (model, held) = bake(&banner_parts(), &block_display(), &icons()).unwrap();
        let corners = || held.quads.iter().flat_map(|q| q.corners);
        let low = corners().map(|c| c[1]).fold(f32::INFINITY, f32::min);
        let high = corners().map(|c| c[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!(low.abs() < 1e-4, "{low}");
        assert!((high - 11.0 / 6.0).abs() < 1e-4, "{high}");
        let front = corners().map(|c| c[2]).fold(f32::INFINITY, f32::min);
        assert!((front - 5.0 / 12.0).abs() < 1e-4, "{front}");
        assert!(matches!(model, ItemModel::Block(_)));
    }

    #[test]
    fn human_skull_has_a_hat_layer() {
        let plain = bake(
            &skull_parts("tile_skeleton", false),
            &block_display(),
            &icons(),
        )
        .unwrap();
        let human = bake(&skull_parts("tile_char", true), &block_display(), &icons()).unwrap();
        assert_eq!(plain.1.quads.len(), 6);
        assert_eq!(human.1.quads.len(), 12);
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
