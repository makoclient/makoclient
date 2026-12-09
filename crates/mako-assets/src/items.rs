use std::collections::HashMap;

use serde_json::Value;

use crate::{Image, Result, VersionJar};

pub const ICON: u32 = 16;
const CELL: u32 = ICON + 2;
const MAX_PARENTS: usize = 16;
const MAX_TEXTURE_LINKS: usize = 8;
const ITEM_MODELS: &str = "assets/minecraft/models/item/";
const ICON_DIRS: [(&str, &str); 2] = [
    ("assets/minecraft/textures/items/", "items/"),
    ("assets/minecraft/textures/blocks/", "blocks/"),
];
const ANIMATED_ICONS: [&str; 2] = ["compass", "clock"];
const MAX_FRAMES: u32 = 128;

pub fn frame_key(stem: &str, frame: usize) -> String {
    format!("items/{stem}#{frame}")
}

const AMBIENT: f32 = 0.4;
const DIFFUSE: f32 = 0.6;
const LIGHTS: [[f32; 3]; 2] = [[0.2, 1.0, -0.7], [-0.2, 1.0, 0.7]];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub icon: [f32; 2],
    pub tint: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuiQuad {
    pub pos: [[f32; 2]; 4],
    pub uv: [[f32; 2]; 4],
    pub shade: f32,
    pub tinted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ItemModel {
    Flat(Vec<Layer>),
    Block(Vec<GuiQuad>),
}

pub const TINT_NONE: u8 = 255;
const THICKNESS: f32 = 1.0 / 16.0;
const SLAB_BACK: f32 = 0.5 - THICKNESS / 2.0;
const SLAB_FRONT: f32 = 0.5 + THICKNESS / 2.0;
const OPAQUE_ALPHA: u8 = 25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeldQuad {
    pub corners: [Vec3; 4],
    pub uv: [[f32; 2]; 4],
    pub normal: Vec3,
    pub tint: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeldModel {
    pub quads: Vec<HeldQuad>,
    pub block: bool,
    pub frame_turned: bool,
    pub third_person: ItemDisplay,
    pub first_person: ItemDisplay,
}

#[derive(Debug, Clone, Default)]
pub struct ItemModels {
    models: HashMap<String, ItemModel>,
    held: HashMap<String, HeldModel>,
}

impl ItemModels {
    pub(crate) fn insert(&mut self, name: &str, model: ItemModel, held: HeldModel) {
        self.models.insert(name.to_string(), model);
        self.held.insert(name.to_string(), held);
    }

    pub fn get(&self, name: &str) -> Option<&ItemModel> {
        self.models.get(name)
    }

    pub fn held(&self, name: &str) -> Option<&HeldModel> {
        self.held.get(name)
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }
}

pub fn place_icons(
    jar: &mut VersionJar,
    rgba: &mut [u8],
    size: u32,
    top: u32,
) -> Result<HashMap<String, [f32; 2]>> {
    let mut sorted: Vec<String> = jar
        .entry_names()
        .into_iter()
        .filter(|n| {
            ICON_DIRS
                .iter()
                .any(|(dir, _)| icon_key(n, dir, "").is_some())
        })
        .collect();
    sorted.sort();
    let cols = size / CELL;
    let rows = (size - top) / CELL;
    let mut icons = HashMap::new();
    let mut index = 0u32;
    for name in &sorted {
        let Some(key) = ICON_DIRS
            .iter()
            .find_map(|(dir, prefix)| icon_key(name, dir, prefix))
        else {
            continue;
        };
        if index >= cols * rows {
            log::warn!("gui atlas full, skipping icon {key}");
            break;
        }
        let image = match crate::decode_png(&jar.read(name)?) {
            Ok(image) if image.width > 0 && image.height >= image.width => image,
            Ok(_) => continue,
            Err(e) => {
                log::warn!("skipping icon {name}: {e}");
                continue;
            }
        };
        let x0 = (index % cols) * CELL;
        let y0 = top + (index / cols) * CELL;
        blit_padded(rgba, size, &image, x0, y0);
        icons.insert(key, [(x0 + 1) as f32, (y0 + 1) as f32]);
        index += 1;
    }
    for stem in ANIMATED_ICONS {
        let path = format!("assets/minecraft/textures/items/{stem}.png");
        let Ok(bytes) = jar.read(&path) else { continue };
        let Ok(image) = crate::decode_png(&bytes) else {
            continue;
        };
        if image.width == 0 || image.rgba.len() != (image.width * image.height * 4) as usize {
            continue;
        }
        let frames = (image.height / image.width).min(MAX_FRAMES) as usize;
        let frame_bytes = (image.width * image.width * 4) as usize;
        for frame in 0..frames {
            if index >= cols * rows {
                log::warn!("gui atlas full, skipping {stem} frames");
                break;
            }
            let Some(pixels) = image
                .rgba
                .get(frame * frame_bytes..(frame + 1) * frame_bytes)
            else {
                break;
            };
            let slice = Image {
                width: image.width,
                height: image.width,
                rgba: pixels.to_vec(),
            };
            let x0 = (index % cols) * CELL;
            let y0 = top + (index / cols) * CELL;
            blit_padded(rgba, size, &slice, x0, y0);
            icons.insert(frame_key(stem, frame), [(x0 + 1) as f32, (y0 + 1) as f32]);
            index += 1;
        }
    }
    Ok(icons)
}

fn icon_key(name: &str, dir: &str, prefix: &str) -> Option<String> {
    let stem = name.strip_prefix(dir)?.strip_suffix(".png")?;
    (!stem.is_empty() && !stem.contains('/')).then(|| format!("{prefix}{stem}"))
}

fn blit_padded(dst: &mut [u8], size: u32, src: &Image, x0: u32, y0: u32) {
    let frame = src.width;
    for y in 0..CELL {
        let sy = (y.saturating_sub(1).min(ICON - 1) * frame / ICON) as usize;
        for x in 0..CELL {
            let sx = (x.saturating_sub(1).min(ICON - 1) * frame / ICON) as usize;
            let s = (sy * src.width as usize + sx) * 4;
            let d = ((y0 + y) as usize * size as usize + (x0 + x) as usize) * 4;
            if let (Some(from), Some(to)) = (src.rgba.get(s..s + 4), dst.get_mut(d..d + 4)) {
                to.copy_from_slice(from);
            }
        }
    }
}

impl VersionJar {
    pub fn item_models(
        &mut self,
        icons: &HashMap<String, [f32; 2]>,
        atlas: &[u8],
        atlas_size: u32,
    ) -> ItemModels {
        let names: Vec<String> = self
            .entry_names()
            .iter()
            .filter_map(|n| n.strip_prefix(ITEM_MODELS)?.strip_suffix(".json"))
            .filter(|n| !n.contains('/'))
            .map(str::to_string)
            .collect();
        let mut models = HashMap::new();
        let mut held = HashMap::new();
        for name in names {
            match self.bake_item(&name, icons, atlas, atlas_size) {
                Ok(Some((model, hand))) => {
                    held.insert(name.clone(), hand);
                    models.insert(name, model);
                }
                Ok(None) => {}
                Err(e) => log::warn!("skipping item model {name}: {e}"),
            }
        }
        ItemModels { models, held }
    }

    fn model_json(&mut self, path: &str) -> Result<Value> {
        let bytes = self.read(&format!("assets/minecraft/models/{path}.json"))?;
        serde_json::from_slice(&bytes)
            .map_err(|e| crate::Error::UnsupportedImage(format!("{path}: {e}")))
    }

    fn bake_item(
        &mut self,
        name: &str,
        icons: &HashMap<String, [f32; 2]>,
        atlas: &[u8],
        atlas_size: u32,
    ) -> Result<Option<(ItemModel, HeldModel)>> {
        let mut chain = vec![self.model_json(&format!("item/{name}"))?];
        let mut generated = false;
        while chain.len() < MAX_PARENTS {
            let Some(parent) = chain
                .last()
                .and_then(|m| m.get("parent"))
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                break;
            };
            match parent.as_str() {
                "builtin/generated" | "builtin/compass" | "builtin/clock" => {
                    generated = true;
                    break;
                }
                "builtin/entity" => return Ok(None),
                path => chain.push(self.model_json(path)?),
            }
        }
        let textures = merged_textures(&chain);
        let display = |key: &str| {
            ItemDisplay::from_json(chain.iter().find_map(|m| m.get("display")?.get(key)))
        };
        let (third_person, first_person) = (display("thirdperson"), display("firstperson"));
        if generated {
            let layers: Vec<Layer> = (0..5u8)
                .map_while(|i| {
                    let texture = resolve(&textures, &format!("layer{i}"))?;
                    Some(Layer {
                        icon: *icons.get(texture)?,
                        tint: i,
                    })
                })
                .collect();
            if layers.is_empty() {
                return Ok(None);
            }
            let mut quads = Vec::new();
            for layer in &layers {
                extrude_icon(atlas, atlas_size, layer.icon, layer.tint, &mut quads);
            }
            let held = HeldModel {
                quads,
                block: false,
                frame_turned: false,
                third_person,
                first_person,
            };
            return Ok(Some((ItemModel::Flat(layers), held)));
        }
        let Some(elements) = chain
            .iter()
            .find_map(|m| m.get("elements").and_then(Value::as_array))
        else {
            return Ok(None);
        };
        let transform = display("gui");
        let mut quads = Vec::new();
        let mut held_quads = Vec::new();
        for element in elements {
            bake_element(
                element,
                &textures,
                icons,
                &transform,
                ICON as f32,
                &mut quads,
            );
            bake_held_element(element, &textures, icons, ICON as f32, &mut held_quads);
        }
        quads.sort_by(|a, b| a.1.total_cmp(&b.1));
        let held = HeldModel {
            quads: held_quads,
            block: true,
            frame_turned: false,
            third_person,
            first_person,
        };
        Ok(Some((
            ItemModel::Block(quads.into_iter().map(|(q, _)| q).collect()),
            held,
        )))
    }
}

fn merged_textures(chain: &[Value]) -> HashMap<String, String> {
    let mut textures = HashMap::new();
    for model in chain.iter().rev() {
        if let Some(map) = model.get("textures").and_then(Value::as_object) {
            for (key, value) in map {
                if let Some(value) = value.as_str() {
                    textures.insert(key.clone(), value.to_string());
                }
            }
        }
    }
    textures
}

fn resolve<'a>(textures: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    let mut current = textures.get(key.strip_prefix('#').unwrap_or(key))?;
    for _ in 0..MAX_TEXTURE_LINKS {
        match current.strip_prefix('#') {
            Some(next) => current = textures.get(next)?,
            None => return Some(current),
        }
    }
    None
}

pub type Vec3 = [f32; 3];

fn rotate_x(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [v[0], v[1] * c - v[2] * s, v[1] * s + v[2] * c]
}

fn rotate_y(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]
}

fn rotate_z(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c, v[2]]
}

fn normalize(v: Vec3) -> Vec3 {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        v
    }
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemDisplay {
    pub rotation: Vec3,
    pub translation: Vec3,
    pub scale: Vec3,
}

impl Default for ItemDisplay {
    fn default() -> Self {
        Self::from_json(None)
    }
}

impl ItemDisplay {
    pub fn from_json(value: Option<&Value>) -> Self {
        let triple = |key: &str, default: f32| -> Vec3 {
            let read = |i: usize| {
                value
                    .and_then(|v| v.get(key))
                    .and_then(|v| v.get(i))
                    .and_then(Value::as_f64)
                    .map_or(default, |v| v as f32)
            };
            [read(0), read(1), read(2)]
        };
        let t = triple("translation", 0.0);
        let s = triple("scale", 1.0);
        Self {
            rotation: triple("rotation", 0.0),
            translation: t.map(|v| (v / 16.0).clamp(-1.5, 1.5)),
            scale: s.map(|v| v.clamp(-4.0, 4.0)),
        }
    }

    fn rotate(&self, v: Vec3) -> Vec3 {
        let v = rotate_z(v, self.rotation[2]);
        let v = rotate_x(v, self.rotation[0]);
        rotate_y(v, self.rotation[1])
    }

    fn point(&self, p: Vec3) -> Vec3 {
        let q = [
            (p[0] - 0.5) * 0.5 * self.scale[0],
            (p[1] - 0.5) * 0.5 * self.scale[1],
            (p[2] - 0.5) * 0.5 * self.scale[2],
        ];
        let q = self.rotate(q);
        let q = [
            (q[0] + self.translation[0]) * 20.0,
            (q[1] + self.translation[1]) * 20.0,
            (q[2] + self.translation[2]) * 20.0,
        ];
        let q = rotate_x(rotate_y(q, -135.0), 210.0);
        [q[0] + 8.0, q[1] + 8.0, -q[2]]
    }

    fn normal(&self, n: Vec3) -> Vec3 {
        let n = rotate_x(rotate_y(self.rotate(n), -135.0), 210.0);
        normalize([n[0], n[1], -n[2]])
    }
}

fn light_dirs() -> [Vec3; 2] {
    LIGHTS.map(|l| rotate_y(rotate_x(normalize(l), 165.0), -30.0))
}

fn brightness(normal: Vec3) -> f32 {
    let lit: f32 = light_dirs()
        .iter()
        .map(|l| DIFFUSE * dot(normal, *l).max(0.0))
        .sum();
    (AMBIENT + lit).min(1.0)
}

const FACES: [(&str, Vec3); 6] = [
    ("down", [0.0, -1.0, 0.0]),
    ("up", [0.0, 1.0, 0.0]),
    ("north", [0.0, 0.0, -1.0]),
    ("south", [0.0, 0.0, 1.0]),
    ("west", [-1.0, 0.0, 0.0]),
    ("east", [1.0, 0.0, 0.0]),
];

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn face_point(face: &str, from: Vec3, to: Vec3, s: f32, t: f32) -> Vec3 {
    let [fx, fy, fz] = from;
    let [tx, ty, tz] = to;
    match face {
        "down" => [lerp(fx, tx, s), fy, lerp(tz, fz, t)],
        "up" => [lerp(fx, tx, s), ty, lerp(fz, tz, t)],
        "north" => [lerp(tx, fx, s), lerp(ty, fy, t), fz],
        "south" => [lerp(fx, tx, s), lerp(ty, fy, t), tz],
        "west" => [fx, lerp(ty, fy, t), lerp(fz, tz, s)],
        _ => [tx, lerp(ty, fy, t), lerp(tz, fz, s)],
    }
}

fn default_uv(face: &str, from: Vec3, to: Vec3) -> [f32; 4] {
    let [fx, fy, fz] = from;
    let [tx, ty, tz] = to;
    match face {
        "down" => [fx, 16.0 - tz, tx, 16.0 - fz],
        "up" => [fx, fz, tx, tz],
        "north" => [16.0 - tx, 16.0 - ty, 16.0 - fx, 16.0 - fy],
        "south" => [fx, 16.0 - ty, tx, 16.0 - fy],
        "west" => [fz, 16.0 - ty, tz, 16.0 - fy],
        _ => [16.0 - tz, 16.0 - ty, 16.0 - fz, 16.0 - fy],
    }
}

fn vec3(value: Option<&Value>) -> Option<Vec3> {
    let v = value?.as_array()?;
    let get = |i: usize| v.get(i).and_then(Value::as_f64).map(|x| x as f32);
    Some([get(0)?, get(1)?, get(2)?])
}

fn element_rotation(element: &Value, p: Vec3) -> Vec3 {
    let Some(rotation) = element.get("rotation") else {
        return p;
    };
    let origin = vec3(rotation.get("origin")).unwrap_or([8.0, 8.0, 8.0]);
    let angle = rotation.get("angle").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let axis = rotation.get("axis").and_then(Value::as_str).unwrap_or("y");
    let rescale = rotation
        .get("rescale")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let mut r = match axis {
        "x" => rotate_x(d, angle),
        "z" => rotate_z(d, angle),
        _ => rotate_y(d, angle),
    };
    if rescale {
        let k = 1.0 / angle.to_radians().cos();
        let keep = match axis {
            "x" => 0,
            "z" => 2,
            _ => 1,
        };
        for (i, v) in r.iter_mut().enumerate() {
            if i != keep {
                *v *= k;
            }
        }
    }
    [r[0] + origin[0], r[1] + origin[1], r[2] + origin[2]]
}

pub(crate) fn bake_element(
    element: &Value,
    textures: &HashMap<String, String>,
    icons: &HashMap<String, [f32; 2]>,
    transform: &ItemDisplay,
    span: f32,
    out: &mut Vec<(GuiQuad, f32)>,
) {
    let (Some(from), Some(to)) = (vec3(element.get("from")), vec3(element.get("to"))) else {
        return;
    };
    let Some(faces) = element.get("faces").and_then(Value::as_object) else {
        return;
    };
    for (face, normal) in FACES {
        let Some(spec) = faces.get(face) else {
            continue;
        };
        let rotated_normal =
            element_rotation(element, [8.0 + normal[0], 8.0 + normal[1], 8.0 + normal[2]]);
        let pivot = element_rotation(element, [8.0, 8.0, 8.0]);
        let local = normalize([
            rotated_normal[0] - pivot[0],
            rotated_normal[1] - pivot[1],
            rotated_normal[2] - pivot[2],
        ]);
        let n = transform.normal(local);
        if n[2] <= 1e-4 {
            continue;
        }
        let Some(texture) = spec
            .get("texture")
            .and_then(Value::as_str)
            .and_then(|t| resolve(textures, t))
        else {
            continue;
        };
        let Some(icon) = icons.get(texture) else {
            continue;
        };
        let uv = match spec.get("uv").and_then(Value::as_array) {
            Some(uv) if uv.len() == 4 => {
                let get = |i: usize| uv[i].as_f64().map_or(0.0, |v| v as f32);
                [get(0), get(1), get(2), get(3)]
            }
            _ => default_uv(face, from, to),
        };
        let turns = spec.get("rotation").and_then(Value::as_i64).unwrap_or(0) / 90;
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let mut pos = [[0.0; 2]; 4];
        let mut tex = [[0.0; 2]; 4];
        let mut depth = 0.0;
        for (i, &(s, t)) in corners.iter().enumerate() {
            let p = element_rotation(element, face_point(face, from, to, s, t));
            let q = transform.point([p[0] / 16.0, p[1] / 16.0, p[2] / 16.0]);
            pos[i] = [q[0], q[1]];
            depth += q[2];
            let (su, tv) = match turns.rem_euclid(4) {
                1 => (t, 1.0 - s),
                2 => (1.0 - s, 1.0 - t),
                3 => (1.0 - t, s),
                _ => (s, t),
            };
            let u = lerp(uv[0], uv[2], su).clamp(0.0, 16.0) / 16.0 * span;
            let v = lerp(uv[1], uv[3], tv).clamp(0.0, 16.0) / 16.0 * span;
            tex[i] = [icon[0] + u, icon[1] + v];
        }
        out.push((
            GuiQuad {
                pos,
                uv: tex,
                shade: brightness(n),
                tinted: spec.get("tintindex").is_some(),
            },
            depth / 4.0,
        ));
    }
}

pub(crate) fn bake_held_element(
    element: &Value,
    textures: &HashMap<String, String>,
    icons: &HashMap<String, [f32; 2]>,
    span: f32,
    out: &mut Vec<HeldQuad>,
) {
    let (Some(from), Some(to)) = (vec3(element.get("from")), vec3(element.get("to"))) else {
        return;
    };
    let Some(faces) = element.get("faces").and_then(Value::as_object) else {
        return;
    };
    for (face, normal) in FACES {
        let Some(spec) = faces.get(face) else {
            continue;
        };
        let Some(icon) = spec
            .get("texture")
            .and_then(Value::as_str)
            .and_then(|t| resolve(textures, t))
            .and_then(|t| icons.get(t))
        else {
            continue;
        };
        let uv = match spec.get("uv").and_then(Value::as_array) {
            Some(uv) if uv.len() == 4 => {
                let get = |i: usize| uv[i].as_f64().map_or(0.0, |v| v as f32);
                [get(0), get(1), get(2), get(3)]
            }
            _ => default_uv(face, from, to),
        };
        let turns = spec.get("rotation").and_then(Value::as_i64).unwrap_or(0) / 90;
        let pivot = element_rotation(element, [8.0, 8.0, 8.0]);
        let pushed = element_rotation(element, [8.0 + normal[0], 8.0 + normal[1], 8.0 + normal[2]]);
        let normal = normalize([
            pushed[0] - pivot[0],
            pushed[1] - pivot[1],
            pushed[2] - pivot[2],
        ]);
        let mut corners = [[0.0; 3]; 4];
        let mut tex = [[0.0; 2]; 4];
        for (i, &(s, t)) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .iter()
            .enumerate()
        {
            let p = element_rotation(element, face_point(face, from, to, s, t));
            corners[i] = p.map(|v| v / 16.0);
            let (su, tv) = match turns.rem_euclid(4) {
                1 => (t, 1.0 - s),
                2 => (1.0 - s, 1.0 - t),
                3 => (1.0 - t, s),
                _ => (s, t),
            };
            let u = lerp(uv[0], uv[2], su).clamp(0.0, 16.0) / 16.0 * span;
            let v = lerp(uv[1], uv[3], tv).clamp(0.0, 16.0) / 16.0 * span;
            tex[i] = [icon[0] + u, icon[1] + v];
        }
        out.push(HeldQuad {
            corners,
            uv: tex,
            normal,
            tint: if spec.get("tintindex").is_some() {
                0
            } else {
                TINT_NONE
            },
        });
    }
}

fn extrude_icon(atlas: &[u8], size: u32, icon: [f32; 2], tint: u8, out: &mut Vec<HeldQuad>) {
    let (ix, iy) = (icon[0] as u32, icon[1] as u32);
    let n = ICON as i32;
    let solid = |px: i32, py: i32| -> bool {
        if !(0..n).contains(&px) || !(0..n).contains(&py) {
            return false;
        }
        let at = (((iy + py as u32) * size + ix + px as u32) * 4 + 3) as usize;
        atlas.get(at).is_some_and(|a| *a > OPAQUE_ALPHA)
    };
    let corner = |x: f32, y: f32, z: f32| -> [f32; 3] { [x, y, z] };
    let (left, top) = (ix as f32, iy as f32);
    let span = ICON as f32;
    out.push(HeldQuad {
        corners: [
            corner(0.0, 1.0, SLAB_FRONT),
            corner(1.0, 1.0, SLAB_FRONT),
            corner(1.0, 0.0, SLAB_FRONT),
            corner(0.0, 0.0, SLAB_FRONT),
        ],
        uv: [
            [left, top],
            [left + span, top],
            [left + span, top + span],
            [left, top + span],
        ],
        normal: [0.0, 0.0, 1.0],
        tint,
    });
    out.push(HeldQuad {
        corners: [
            corner(1.0, 1.0, SLAB_BACK),
            corner(0.0, 1.0, SLAB_BACK),
            corner(0.0, 0.0, SLAB_BACK),
            corner(1.0, 0.0, SLAB_BACK),
        ],
        uv: [
            [left + span, top],
            [left, top],
            [left, top + span],
            [left + span, top + span],
        ],
        normal: [0.0, 0.0, -1.0],
        tint,
    });
    let (b, f) = (SLAB_BACK, SLAB_FRONT);
    for py in 0..n {
        for px in 0..n {
            if !solid(px, py) {
                continue;
            }
            let x0 = px as f32 / span;
            let x1 = (px + 1) as f32 / span;
            let y1 = 1.0 - py as f32 / span;
            let y0 = 1.0 - (py + 1) as f32 / span;
            let center = [left + px as f32 + 0.5, top + py as f32 + 0.5];
            let mut edge = |open: bool, corners: [[f32; 3]; 4], normal: [f32; 3]| {
                if open {
                    out.push(HeldQuad {
                        corners,
                        uv: [center; 4],
                        normal,
                        tint,
                    });
                }
            };
            edge(
                !solid(px - 1, py),
                [
                    corner(x0, y1, b),
                    corner(x0, y1, f),
                    corner(x0, y0, f),
                    corner(x0, y0, b),
                ],
                [-1.0, 0.0, 0.0],
            );
            edge(
                !solid(px + 1, py),
                [
                    corner(x1, y1, f),
                    corner(x1, y1, b),
                    corner(x1, y0, b),
                    corner(x1, y0, f),
                ],
                [1.0, 0.0, 0.0],
            );
            edge(
                !solid(px, py - 1),
                [
                    corner(x0, y1, b),
                    corner(x1, y1, b),
                    corner(x1, y1, f),
                    corner(x0, y1, f),
                ],
                [0.0, 1.0, 0.0],
            );
            edge(
                !solid(px, py + 1),
                [
                    corner(x0, y0, f),
                    corner(x1, y0, f),
                    corner(x1, y0, b),
                    corner(x0, y0, b),
                ],
                [0.0, -1.0, 0.0],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(a: Vec3, b: Vec3) -> Vec3 {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn cross(a: Vec3, b: Vec3) -> Vec3 {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn sprite(solid: &[(u32, u32)]) -> Vec<u8> {
        let size = 32u32;
        let mut rgba = vec![0u8; (size * size * 4) as usize];
        for &(x, y) in solid {
            let at = (((8 + y) * size + 4 + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[200, 100, 50, 255]);
        }
        rgba
    }

    #[test]
    fn a_single_pixel_extrudes_to_a_slab_with_four_edges() {
        let rgba = sprite(&[(3, 5)]);
        let mut quads = Vec::new();
        extrude_icon(&rgba, 32, [4.0, 8.0], 2, &mut quads);
        assert_eq!(quads.len(), 2 + 4);
        assert!(quads.iter().all(|q| q.tint == 2));
        for q in &quads {
            let [tl, tr, _, bl] = q.corners;
            let inward = cross(sub(tr, tl), sub(bl, tl));
            let dot = inward[0] * q.normal[0] + inward[1] * q.normal[1] + inward[2] * q.normal[2];
            assert!(dot < 0.0, "{q:?}");
            for c in q.corners {
                assert!(
                    (0.0..=1.0).contains(&c[0]) && (0.0..=1.0).contains(&c[1]),
                    "{c:?}"
                );
                assert!((SLAB_BACK - 1e-6..=SLAB_FRONT + 1e-6).contains(&c[2]));
            }
        }
        let edge = quads.last().unwrap();
        assert_eq!(edge.uv, [[4.0 + 3.5, 8.0 + 5.5]; 4]);
    }

    #[test]
    fn shared_edges_between_neighbouring_pixels_are_skipped() {
        let mut quads = Vec::new();
        extrude_icon(&sprite(&[(1, 1), (2, 1)]), 32, [4.0, 8.0], 0, &mut quads);
        assert_eq!(quads.len(), 2 + 6);
        let mut empty = Vec::new();
        extrude_icon(&sprite(&[]), 32, [4.0, 8.0], 0, &mut empty);
        assert_eq!(empty.len(), 2);
        let mut outside = Vec::new();
        extrude_icon(&[], 32, [4.0, 8.0], 0, &mut outside);
        assert_eq!(outside.len(), 2);
    }

    #[test]
    fn pixels_on_the_icon_border_get_edges_facing_out() {
        let mut quads = Vec::new();
        extrude_icon(&sprite(&[(0, 0)]), 32, [4.0, 8.0], 0, &mut quads);
        assert_eq!(quads.len(), 2 + 4);
        assert!(
            quads
                .iter()
                .any(|q| q.normal == [-1.0, 0.0, 0.0] && q.corners[0][0] == 0.0)
        );
    }

    #[test]
    fn held_cubes_keep_all_six_faces_inside_the_unit_block() {
        let (textures, icons) = cube_textures();
        let mut quads = Vec::new();
        bake_held_element(&cube(), &textures, &icons, ICON as f32, &mut quads);
        assert_eq!(quads.len(), 6);
        for q in &quads {
            assert_eq!(q.tint, TINT_NONE);
            let [tl, tr, _, bl] = q.corners;
            let inward = cross(sub(tr, tl), sub(bl, tl));
            let dot = inward[0] * q.normal[0] + inward[1] * q.normal[1] + inward[2] * q.normal[2];
            assert!(dot < 0.0, "{q:?}");
            for c in q.corners {
                assert!(c.iter().all(|v| (0.0..=1.0).contains(v)), "{c:?}");
            }
            for uv in q.uv {
                assert!((100.0..=116.0).contains(&uv[0]) && (200.0..=216.0).contains(&uv[1]));
            }
        }
        let top = quads.iter().find(|q| q.normal == [0.0, 1.0, 0.0]).unwrap();
        assert!(top.corners.iter().all(|c| c[1] == 1.0));
    }

    #[test]
    fn display_defaults_are_the_identity() {
        let d = ItemDisplay::default();
        assert_eq!(d.rotation, [0.0; 3]);
        assert_eq!(d.translation, [0.0; 3]);
        assert_eq!(d.scale, [1.0; 3]);
        let v = serde_json::json!({
            "rotation": [0, 90, -35], "translation": [0, 1.25, -3.5], "scale": [0.85, 0.85, 0.85]
        });
        let parsed = ItemDisplay::from_json(Some(&v));
        assert_eq!(parsed.rotation, [0.0, 90.0, -35.0]);
        assert!((parsed.translation[2] + 3.5 / 16.0).abs() < 1e-6);
        assert_eq!(parsed.scale, [0.85; 3]);
    }

    fn cube_textures() -> (HashMap<String, String>, HashMap<String, [f32; 2]>) {
        let mut textures = HashMap::new();
        textures.insert("all".to_string(), "blocks/stone".to_string());
        let mut icons = HashMap::new();
        icons.insert("blocks/stone".to_string(), [100.0, 200.0]);
        (textures, icons)
    }

    fn cube() -> Value {
        let face = serde_json::json!({ "texture": "#all" });
        serde_json::json!({
            "from": [0, 0, 0],
            "to": [16, 16, 16],
            "faces": {
                "down": face, "up": face, "north": face,
                "south": face, "west": face, "east": face
            }
        })
    }

    #[test]
    fn a_cube_shows_three_faces_inside_the_slot() {
        let (textures, icons) = cube_textures();
        let mut quads = Vec::new();
        bake_element(
            &cube(),
            &textures,
            &icons,
            &ItemDisplay::from_json(None),
            ICON as f32,
            &mut quads,
        );
        assert_eq!(quads.len(), 3);
        let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (q, _) in &quads {
            for p in q.pos {
                for i in 0..2 {
                    min[i] = min[i].min(p[i]);
                    max[i] = max[i].max(p[i]);
                }
            }
            for uv in q.uv {
                assert!((100.0..=116.0).contains(&uv[0]) && (200.0..=216.0).contains(&uv[1]));
            }
        }
        let width = max[0] - min[0];
        let height = max[1] - min[1];
        assert!((width - 14.142).abs() < 0.01, "{width}");
        assert!((height - 15.731).abs() < 0.01, "{height}");
        assert!((min[0] + max[0] - 16.0).abs() < 0.01);
        let top = quads
            .iter()
            .map(|(q, _)| q)
            .max_by(|a, b| a.shade.total_cmp(&b.shade))
            .unwrap();
        assert_eq!(top.shade, 1.0);
        let mut shades: Vec<f32> = quads.iter().map(|(q, _)| q.shade).collect();
        shades.sort_by(f32::total_cmp);
        assert!(shades[0] < shades[1] && shades[1] < shades[2]);
    }

    #[test]
    fn display_rotation_turns_the_model() {
        let (textures, icons) = cube_textures();
        let mut slab = cube();
        slab["to"] = serde_json::json!([16, 16, 8]);
        let mut plain = Vec::new();
        bake_element(
            &slab,
            &textures,
            &icons,
            &ItemDisplay::from_json(None),
            ICON as f32,
            &mut plain,
        );
        let turned = serde_json::json!({ "rotation": [0, 90, 0] });
        let mut quads = Vec::new();
        bake_element(
            &slab,
            &textures,
            &icons,
            &ItemDisplay::from_json(Some(&turned)),
            ICON as f32,
            &mut quads,
        );
        assert_eq!(quads.len(), 3);
        let brightest = |q: &[(GuiQuad, f32)]| {
            q.iter()
                .max_by(|a, b| a.0.shade.total_cmp(&b.0.shade))
                .map(|(q, _)| q.pos.iter().map(|p| p[0]).sum::<f32>() / 4.0)
                .unwrap_or(0.0)
        };
        let side = |q: &[(GuiQuad, f32)]| {
            q.iter()
                .min_by(|a, b| a.0.shade.total_cmp(&b.0.shade))
                .map(|(q, _)| q.pos.iter().map(|p| p[0]).sum::<f32>() / 4.0)
                .unwrap_or(0.0)
        };
        assert!((brightest(&plain) - brightest(&quads)).abs() < 0.01);
        assert!((side(&plain) - side(&quads)).abs() > 1.0);
    }

    #[test]
    fn texture_links_resolve_and_loops_stop() {
        let mut textures = HashMap::new();
        textures.insert("side".to_string(), "#all".to_string());
        textures.insert("all".to_string(), "blocks/dirt".to_string());
        textures.insert("a".to_string(), "#b".to_string());
        textures.insert("b".to_string(), "#a".to_string());
        assert_eq!(resolve(&textures, "#side"), Some("blocks/dirt"));
        assert_eq!(resolve(&textures, "side"), Some("blocks/dirt"));
        assert_eq!(resolve(&textures, "#a"), None);
        assert_eq!(resolve(&textures, "#missing"), None);
    }

    #[test]
    fn padded_blit_repeats_edges() {
        let mut src = Image {
            width: 16,
            height: 32,
            rgba: vec![0; 16 * 32 * 4],
        };
        src.rgba[0..4].copy_from_slice(&[9, 8, 7, 6]);
        let size = 64;
        let mut dst = vec![0u8; (size * size * 4) as usize];
        blit_padded(&mut dst, size, &src, 0, 0);
        let px = |x: u32, y: u32| {
            let i = ((y * size + x) * 4) as usize;
            [dst[i], dst[i + 1], dst[i + 2], dst[i + 3]]
        };
        assert_eq!(px(0, 0), [9, 8, 7, 6]);
        assert_eq!(px(1, 1), [9, 8, 7, 6]);
        assert_eq!(px(2, 2), [0, 0, 0, 0]);
    }
}
