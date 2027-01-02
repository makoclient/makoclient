use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde_json::Value;

use crate::block_models::turn_element_point;
use crate::item_definitions::{
    MISSING_MODEL, is_model_texture, look_parts, missing_texture, special_item,
};
use crate::{
    Blockstate, DecodedBlocks, GUI_ICONS_EXTRA_HEIGHT, GUI_ICONS_EXTRA_TOP, Image, Result,
    VersionJar, bake_variants, blockstate_path, state_tint,
};

pub const ICON: u32 = 16;
const MAX_ICON_SIZE: u32 = 128;
/// The longest side of an item icon and of any other icon, tried in order until all of them fit.
const ICON_LIMITS: [[u32; 2]; 5] = [
    [MAX_ICON_SIZE, MAX_ICON_SIZE],
    [MAX_ICON_SIZE, 32],
    [64, 32],
    [32, 32],
    [ICON, ICON],
];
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
    pub icon: [f32; 3],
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
/// The tint of the faces of a [`HeldSprite`] that take the colour of the stack.
pub const TINT_STACK: u8 = 254;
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
    /// The `head` display: how the item sits on a head (a helmet slot).
    pub head: ItemDisplay,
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

    /// The held model of a flat item with another picture on its first layer, cut to the outline
    /// of that picture: it can be finer than the item's own, and of another shape.
    pub fn held_with_icon(
        &self,
        name: &str,
        icon: [f32; 3],
        atlas: &[u8],
        atlas_size: u32,
    ) -> Option<HeldModel> {
        let ItemModel::Flat(layers) = self.get(name)? else {
            return None;
        };
        let mut layers = layers.clone();
        layers.first_mut()?.icon = icon;
        let held = self.held(name)?;
        Some(HeldModel {
            quads: extrude_layers(&layers, atlas, atlas_size),
            block: held.block,
            frame_turned: held.frame_turned,
            third_person: held.third_person,
            first_person: held.first_person,
            head: held.head,
        })
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }
}

struct IconPacker {
    size: u32,
    top: u32,
    cols: u32,
    rows: u32,
    index: u32,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    extra_bottom: u32,
    limit: u32,
    /// An icon got fewer texels than its limit allows, for want of room.
    crowded: bool,
}

impl IconPacker {
    fn new(size: u32, top: u32) -> Self {
        Self {
            size,
            top,
            cols: size / CELL,
            rows: (size - top) / CELL,
            index: 0,
            shelf_x: 0,
            shelf_y: GUI_ICONS_EXTRA_TOP,
            shelf_h: 0,
            extra_bottom: GUI_ICONS_EXTRA_TOP + GUI_ICONS_EXTRA_HEIGHT,
            limit: MAX_ICON_SIZE,
            crowded: false,
        }
    }

    fn place(&mut self, rgba: &mut [u8], image: &Image) -> Option<[f32; 3]> {
        let target = image.width.min(self.limit);
        if target > ICON {
            if let Some(placed) = self.shelve(rgba, image, target) {
                return Some(placed);
            }
            self.crowded = true;
        }
        if self.index >= self.cols * self.rows {
            return self.shelve(rgba, image, ICON);
        }
        let x0 = (self.index % self.cols) * CELL;
        let y0 = self.top + (self.index / self.cols) * CELL;
        self.index += 1;
        blit_padded(rgba, self.size, image, x0, y0);
        Some([(x0 + 1) as f32, (y0 + 1) as f32, ICON as f32])
    }

    fn shelve(&mut self, rgba: &mut [u8], image: &Image, target: u32) -> Option<[f32; 3]> {
        if rgba.len() < (self.extra_bottom * self.size * 4) as usize {
            return None;
        }
        let cell = target + 2;
        if self.shelf_x + cell > self.size {
            self.shelf_y += self.shelf_h;
            self.shelf_x = 0;
            self.shelf_h = 0;
        }
        if self.shelf_y + cell > self.extra_bottom {
            return None;
        }
        let (x0, y0) = (self.shelf_x, self.shelf_y);
        self.shelf_x += cell;
        self.shelf_h = self.shelf_h.max(cell);
        blit_padded_sized(rgba, self.size, image, x0, y0, target);
        Some([(x0 + 1) as f32, (y0 + 1) as f32, target as f32])
    }
}

pub(crate) fn place_icons_with_blocks(
    jar: &mut VersionJar,
    rgba: &mut [u8],
    size: u32,
    top: u32,
    decoded_blocks: Option<&DecodedBlocks>,
) -> Result<(HashMap<String, [f32; 3]>, crate::CitIcons)> {
    let block_map: FxHashMap<&str, &Image> = decoded_blocks
        .map(|decoded| {
            decoded
                .tiles
                .iter()
                .map(|(stem, img)| (stem.as_str(), img))
                .collect()
        })
        .unwrap_or_default();
    let block_dir = decoded_blocks.map(|d| d.dir);

    let sorted = jar.names_matching(|n| {
        ICON_DIRS
            .iter()
            .any(|(dir, _)| icon_key(n, dir, "").is_some())
    });
    let mut pending_raw: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut entries: Vec<(String, Option<&Image>)> = Vec::with_capacity(sorted.len());
    let mut names: Vec<&str> = Vec::with_capacity(sorted.len());

    for name in &sorted {
        let Some(key) = ICON_DIRS
            .iter()
            .find_map(|(dir, prefix)| icon_key(name, dir, prefix))
        else {
            continue;
        };
        let cached = block_dir
            .and_then(|dir| name.strip_prefix(dir))
            .and_then(|rest| rest.strip_suffix(".png"))
            .and_then(|stem| block_map.get(stem).copied());
        if cached.is_none()
            && let Ok(bytes) = jar.read(name)
        {
            pending_raw.push((entries.len(), bytes));
        }
        entries.push((key, cached));
        names.push(name);
    }

    let decoded_raw: Vec<(usize, Option<Image>)> = pending_raw
        .into_par_iter()
        .map(|(slot, bytes)| {
            let animated = is_animated(&entries[slot].0);
            let image = crate::decode_png(&bytes)
                .ok()
                .and_then(icon_strip)
                .map(|image| trim_icon(image, animated));
            (slot, image)
        })
        .collect();
    let mut decoded_slots: Vec<Option<Image>> = vec![None; entries.len()];
    for (slot, img) in decoded_raw {
        decoded_slots[slot] = img;
    }
    for (slot, (_, cached)) in entries.iter().enumerate() {
        if cached.is_none() && decoded_slots[slot].is_none() {
            let animated = is_animated(&entries[slot].0);
            decoded_slots[slot] = jar
                .usable_image(names[slot], |image| {
                    icon_strip(image).map(|image| trim_icon(image, animated))
                })
                .inspect_err(|error| log::warn!("skipping icon {}: {error}", names[slot]))
                .ok();
        }
    }

    let mut pictures: Vec<(String, Cow<'_, Image>)> = Vec::with_capacity(entries.len());
    let mut animated_sources: [Option<Image>; ANIMATED_ICONS.len()] = [None, None];
    for (slot, (key, cached)) in entries.iter().enumerate() {
        let img = cached.or(decoded_slots[slot].as_ref());
        let Some(image) = img else {
            continue;
        };
        if image.width == 0 || image.height < image.width {
            continue;
        }
        if let Some(pos) = ANIMATED_ICONS
            .iter()
            .position(|stem| key.strip_prefix("items/") == Some(*stem))
        {
            animated_sources[pos] = Some((*image).clone());
        }
        pictures.push((key.clone(), Cow::Borrowed(image)));
    }

    for (pos, stem) in ANIMATED_ICONS.iter().enumerate() {
        let image = match animated_sources[pos].take() {
            Some(img) => img,
            None => {
                let path = format!("assets/minecraft/textures/items/{stem}.png");
                let Ok(bytes) = jar.read(&path) else { continue };
                let Ok(image) = crate::decode_png(&bytes) else {
                    continue;
                };
                image
            }
        };
        if image.width == 0 || image.rgba.len() != (image.width * image.height * 4) as usize {
            continue;
        }
        let frames = (image.height / image.width).min(MAX_FRAMES) as usize;
        let frame_bytes = (image.width * image.width * 4) as usize;
        for frame in 0..frames {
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
            pictures.push((frame_key(stem, frame), Cow::Owned(slice)));
        }
    }

    let known: BTreeSet<String> = pictures.iter().map(|(key, _)| key.clone()).collect();
    for texture in jar.pack_item_textures() {
        if known.contains(&texture) {
            continue;
        }
        let (namespace, path) = split_id(&texture);
        let path = format!("assets/{namespace}/textures/{path}.png");
        let image = match jar.usable_image(&path, |image| {
            icon_strip(image).map(|image| trim_icon(image, false))
        }) {
            Ok(image) => shrink(image, MAX_ICON_SIZE),
            Err(error) => {
                log::warn!("skipping icon {path}: {error}");
                continue;
            }
        };
        pictures.push((texture, Cow::Owned(image)));
    }
    let pending_cit = crate::cit::load_cit_icons(jar);
    for (key, image) in &pending_cit.textures {
        pictures.push((
            key.clone(),
            Cow::Owned(shrink(image.clone(), MAX_ICON_SIZE)),
        ));
    }
    let icons = pack_icons(rgba, size, top, &pictures);
    let cit_icons = pending_cit.finish(&icons);
    Ok((icons, cit_icons))
}

/// Places every icon as fine as all of them fit together.
fn pack_icons(
    rgba: &mut [u8],
    size: u32,
    top: u32,
    pictures: &[(String, Cow<'_, Image>)],
) -> HashMap<String, [f32; 3]> {
    let mut limits = ICON_LIMITS.into_iter();
    let mut limit = limits.next().unwrap_or([ICON; 2]);
    loop {
        let mut packer = IconPacker::new(size, top);
        let mut icons = HashMap::with_capacity(pictures.len());
        let mut left_out = 0;
        for (key, image) in pictures {
            let item = key.starts_with("items/") && !key.contains('#');
            packer.limit = limit[usize::from(!item)];
            match packer.place(rgba, image) {
                Some(placed) => {
                    icons.insert(key.clone(), placed);
                }
                None => left_out += 1,
            }
        }
        if packer.crowded
            && let Some(next) = limits.next()
        {
            limit = next;
            continue;
        }
        if limit != ICON_LIMITS[0] {
            log::info!(
                "item icons of at most {} texels and others of at most {}: finer ones do not all fit",
                limit[0],
                limit[1]
            );
        }
        if left_out > 0 {
            log::warn!("gui atlas full, skipping {left_out} icons");
        }
        return icons;
    }
}

fn is_animated(key: &str) -> bool {
    key.strip_prefix("items/")
        .is_some_and(|stem| ANIMATED_ICONS.contains(&stem))
}

/// Keeps only what the atlas samples of an item picture: the first frame (every frame of the
/// compass and the clock), at most `MAX_ICON_SIZE` wide. Each kept pixel is the one the blit
/// would have taken from the full picture, so a high-resolution pack is not held whole.
fn trim_icon(image: Image, animated: bool) -> Image {
    let width = image.width as usize;
    let side = width.min(MAX_ICON_SIZE as usize);
    let frames = if animated {
        (image.height / image.width).min(MAX_FRAMES) as usize
    } else {
        1
    };
    if image.rgba.len() != width * image.height as usize * 4
        || (side == width && image.height as usize == frames * side)
    {
        return image;
    }
    let mut rgba = Vec::with_capacity(side * side * frames * 4);
    for frame in 0..frames {
        for y in 0..side {
            let row = (frame * width + y * width / side) * width;
            for x in 0..side {
                let at = (row + x * width / side) * 4;
                rgba.extend_from_slice(&image.rgba[at..at + 4]);
            }
        }
    }
    Image {
        width: side as u32,
        height: (side * frames) as u32,
        rgba,
    }
}

fn shrink(image: Image, side: u32) -> Image {
    if image.width <= side {
        return image;
    }
    let width = image.width as usize;
    let side = side as usize;
    let mut rgba = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        let row = (y * width / side) * width;
        for x in 0..side {
            let at = (row + x * width / side) * 4;
            rgba.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }
    Image {
        width: side as u32,
        height: side as u32,
        rgba,
    }
}

/// An item picture is a square or a strip of them.
fn icon_strip(image: Image) -> Option<Image> {
    (image.width > 0 && image.height >= image.width).then_some(image)
}

fn icon_key(name: &str, dir: &str, prefix: &str) -> Option<String> {
    let stem = name.strip_prefix(dir)?.strip_suffix(".png")?;
    (!stem.is_empty() && !stem.contains('/')).then(|| format!("{prefix}{stem}"))
}

fn blit_padded(dst: &mut [u8], size: u32, src: &Image, x0: u32, y0: u32) {
    blit_padded_sized(dst, size, src, x0, y0, ICON);
}

fn blit_padded_sized(dst: &mut [u8], size: u32, src: &Image, x0: u32, y0: u32, icon_size: u32) {
    let frame = src.width;
    let cell = icon_size + 2;
    for y in 0..cell {
        let sy = (y.saturating_sub(1).min(icon_size - 1) * frame / icon_size) as usize;
        for x in 0..cell {
            let sx = (x.saturating_sub(1).min(icon_size - 1) * frame / icon_size) as usize;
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
        icons: &HashMap<String, [f32; 3]>,
        atlas: &[u8],
        atlas_size: u32,
    ) -> ItemModels {
        let names: Vec<String> = self
            .names_matching(|n| n.starts_with(ITEM_MODELS) && n.ends_with(".json"))
            .iter()
            .filter_map(|n| n.strip_prefix(ITEM_MODELS)?.strip_suffix(".json"))
            .filter(|n| !n.contains('/'))
            .map(str::to_string)
            .collect();
        let baked: Vec<_> = names
            .par_iter()
            .with_min_len(crate::READS_PER_JOB)
            .map_init(
                || (self.clone(), FxHashMap::default()),
                |(jar, json_cache), name| jar.bake_item(name, icons, atlas, atlas_size, json_cache),
            )
            .collect();
        let mut models = HashMap::new();
        let mut held = HashMap::new();
        for (name, item) in names.into_iter().zip(baked) {
            match item {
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

    fn item_chain(
        &mut self,
        name: &str,
        json_cache: &mut FxHashMap<String, Arc<Value>>,
    ) -> Result<(Vec<Arc<Value>>, ModelRoot)> {
        let mut chain = vec![self.model_json_cached(&format!("item/{name}"), json_cache)?];
        while chain.len() < MAX_PARENTS {
            let Some(parent) = chain
                .last()
                .and_then(|m| m.get("parent"))
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                break;
            };
            let parent = without_namespace(&parent);
            match parent {
                "builtin/generated" | "builtin/compass" | "builtin/clock" => {
                    return Ok((chain, ModelRoot::Generated));
                }
                "builtin/entity" => return Ok((chain, ModelRoot::Entity)),
                path => chain.push(self.model_json_cached(path, json_cache)?),
            }
        }
        Ok((chain, ModelRoot::Elements))
    }

    fn pack_item_textures(&mut self) -> BTreeSet<String> {
        let mut wanted = BTreeSet::new();
        if self.packs.is_empty() {
            return wanted;
        }
        let names = self.names_matching(|n| n.starts_with(ITEM_MODELS) && n.ends_with(".json"));
        let mut cache = FxHashMap::default();
        for path in &names {
            let Some(name) = path
                .strip_prefix(ITEM_MODELS)
                .and_then(|n| n.strip_suffix(".json"))
            else {
                continue;
            };
            if name.contains('/') || self.read_base(path).is_err() {
                continue;
            }
            let Ok((chain, root)) = self.item_chain(name, &mut cache) else {
                continue;
            };
            let textures = item_textures(&chain);
            match root {
                ModelRoot::Entity => {}
                ModelRoot::Generated => wanted.extend(
                    (0..5)
                        .map_while(|i| resolve(&textures, &format!("layer{i}")))
                        .map(str::to_string),
                ),
                ModelRoot::Elements => wanted.extend(
                    chain
                        .iter()
                        .find_map(|m| m.get("elements").and_then(Value::as_array))
                        .into_iter()
                        .flatten()
                        .filter_map(|e| e.get("faces")?.as_object())
                        .flat_map(|faces| faces.values())
                        .filter_map(|face| face.get("texture")?.as_str())
                        .filter_map(|t| resolve(&textures, t))
                        .map(str::to_string),
                ),
            }
        }
        wanted
    }

    fn model_json_cached(
        &mut self,
        path: &str,
        cache: &mut FxHashMap<String, Arc<Value>>,
    ) -> Result<Arc<Value>> {
        if let Some(cached) = cache.get(path) {
            return Ok(Arc::clone(cached));
        }
        let (namespace, file) = split_id(path);
        let bytes = self.read(&format!("assets/{namespace}/models/{file}.json"))?;
        let parsed: Arc<Value> = Arc::new(
            serde_json::from_slice(&bytes)
                .map_err(|e| crate::Error::UnsupportedImage(format!("{path}: {e}")))?,
        );
        cache.insert(path.to_string(), Arc::clone(&parsed));
        Ok(parsed)
    }

    fn bake_item(
        &mut self,
        name: &str,
        icons: &HashMap<String, [f32; 3]>,
        atlas: &[u8],
        atlas_size: u32,
        json_cache: &mut FxHashMap<String, Arc<Value>>,
    ) -> Result<Option<(ItemModel, HeldModel)>> {
        let (chain, root) = self.item_chain(name, json_cache)?;
        if root == ModelRoot::Entity {
            return Ok(None);
        }
        let textures = item_textures(&chain);
        let display = |key: &str| {
            ItemDisplay::from_json(chain.iter().find_map(|m| m.get("display")?.get(key)))
        };
        let (third_person, first_person) = (display("thirdperson"), display("firstperson"));
        if root == ModelRoot::Generated {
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
            let held = HeldModel {
                quads: extrude_layers(&layers, atlas, atlas_size),
                block: false,
                frame_turned: false,
                third_person,
                first_person,
                head: display("head"),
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
        held_quads.shrink_to_fit();
        let mut quads: Vec<GuiQuad> = quads.into_iter().map(|(q, _)| q).collect();
        quads.shrink_to_fit();
        let held = HeldModel {
            quads: held_quads,
            block: true,
            frame_turned: false,
            third_person,
            first_person,
            head: display("head"),
        };
        Ok(Some((ItemModel::Block(quads), held)))
    }
}

fn extrude_layers(layers: &[Layer], atlas: &[u8], atlas_size: u32) -> Vec<HeldQuad> {
    let mut quads = Vec::new();
    for layer in layers {
        let extrude = if layer.icon[2] > 2.0 * ICON as f32 {
            extrude_outline
        } else {
            extrude_icon
        };
        extrude(atlas, atlas_size, layer.icon, layer.tint, &mut quads);
    }
    // The models stay for the whole run.
    quads.shrink_to_fit();
    quads
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelRoot {
    Generated,
    Entity,
    Elements,
}

fn split_id(id: &str) -> (&str, &str) {
    id.split_once(':').unwrap_or(("minecraft", id))
}

fn item_textures(chain: &[Arc<Value>]) -> HashMap<String, String> {
    let mut textures = merged_textures(chain);
    for value in textures.values_mut() {
        *value = without_namespace(value).to_string();
    }
    textures
}

fn merged_textures(chain: &[Arc<Value>]) -> HashMap<String, String> {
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
    /// The display of the other hand.
    pub fn mirrored(mut self) -> Self {
        self.translation[0] = -self.translation[0];
        self.rotation[1] = -self.rotation[1];
        self.rotation[2] = -self.rotation[2];
        self
    }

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
    AMBIENT + lit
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

pub(crate) fn bake_element(
    element: &Value,
    textures: &HashMap<String, String>,
    icons: &HashMap<String, [f32; 3]>,
    transform: &ItemDisplay,
    _span: f32,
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
            turn_element_point(element, [8.0 + normal[0], 8.0 + normal[1], 8.0 + normal[2]]);
        let pivot = turn_element_point(element, [8.0, 8.0, 8.0]);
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
            let p = turn_element_point(element, face_point(face, from, to, s, t));
            let q = transform.point([p[0] / 16.0, p[1] / 16.0, p[2] / 16.0]);
            pos[i] = [q[0], q[1]];
            depth += q[2];
            let (su, tv) = match turns.rem_euclid(4) {
                1 => (t, 1.0 - s),
                2 => (1.0 - s, 1.0 - t),
                3 => (1.0 - t, s),
                _ => (s, t),
            };
            let u = lerp(uv[0], uv[2], su).clamp(0.0, 16.0) / 16.0 * icon[2];
            let v = lerp(uv[1], uv[3], tv).clamp(0.0, 16.0) / 16.0 * icon[2];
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
    icons: &HashMap<String, [f32; 3]>,
    _span: f32,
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
        let pivot = turn_element_point(element, [8.0, 8.0, 8.0]);
        let pushed =
            turn_element_point(element, [8.0 + normal[0], 8.0 + normal[1], 8.0 + normal[2]]);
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
            let p = turn_element_point(element, face_point(face, from, to, s, t));
            corners[i] = p.map(|v| v / 16.0);
            let (su, tv) = match turns.rem_euclid(4) {
                1 => (t, 1.0 - s),
                2 => (1.0 - s, 1.0 - t),
                3 => (1.0 - t, s),
                _ => (s, t),
            };
            let u = lerp(uv[0], uv[2], su).clamp(0.0, 16.0) / 16.0 * icon[2];
            let v = lerp(uv[1], uv[3], tv).clamp(0.0, 16.0) / 16.0 * icon[2];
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

/// The front and the back of a flat item.
fn push_icon_faces([left, top, span]: [f32; 3], tint: u8, out: &mut Vec<HeldQuad>) {
    let corner = |x: f32, y: f32, z: f32| -> [f32; 3] { [x, y, z] };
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
}

/// [`extrude_icon`] with one face for each straight piece of the outline: a fine texture has an
/// outline of hundreds of texels.
fn extrude_outline(atlas: &[u8], size: u32, icon: [f32; 3], tint: u8, out: &mut Vec<HeldQuad>) {
    /// So that no face reaches the texel after its last one.
    const INSET: f32 = 1.0 / 64.0;
    let [left, top, span] = icon;
    let n = span as i32;
    let solid = |x: i32, y: i32| -> bool {
        if !(0..n).contains(&x) || !(0..n).contains(&y) {
            return false;
        }
        let at = (((top as u32 + y as u32) * size + left as u32 + x as u32) * 4 + 3) as usize;
        atlas.get(at).is_some_and(|alpha| *alpha > OPAQUE_ALPHA)
    };
    push_icon_faces(icon, tint, out);
    let (b, f) = (SLAB_BACK, SLAB_FRONT);
    // The side to look at, whether its pieces run down, and which way its texels are open.
    let sides = [
        ([-1.0, 0.0, 0.0], true, -1),
        ([1.0, 0.0, 0.0], true, 1),
        ([0.0, 1.0, 0.0], false, -1),
        ([0.0, -1.0, 0.0], false, 1),
    ];
    for (normal, down, open) in sides {
        for line in 0..n {
            let edge = |i: i32| {
                let (x, y) = if down { (line, i) } else { (i, line) };
                let (ox, oy) = if down {
                    (line + open, i)
                } else {
                    (i, line + open)
                };
                solid(x, y) && !solid(ox, oy)
            };
            let mut i = 0;
            while i < n {
                if !edge(i) {
                    i += 1;
                    continue;
                }
                let first = i;
                while i < n && edge(i) {
                    i += 1;
                }
                let (from, to) = (first as f32, i as f32);
                let (near, far) = (from + INSET, to - INSET);
                let at = (line + i32::from(open > 0)) as f32 / span;
                let middle = line as f32 + 0.5;
                let (corners, uv) = if down {
                    let (high, low) = (1.0 - from / span, 1.0 - to / span);
                    let (first, second) = if open > 0 { (f, b) } else { (b, f) };
                    let (u, v0, v1) = (left + middle, top + near, top + far);
                    (
                        [
                            [at, high, first],
                            [at, high, second],
                            [at, low, second],
                            [at, low, first],
                        ],
                        [[u, v0], [u, v0], [u, v1], [u, v1]],
                    )
                } else {
                    let (x0, x1, y) = (from / span, to / span, 1.0 - at);
                    let (first, second) = if open > 0 { (f, b) } else { (b, f) };
                    let (v, u0, u1) = (top + middle, left + near, left + far);
                    (
                        [
                            [x0, y, first],
                            [x1, y, first],
                            [x1, y, second],
                            [x0, y, second],
                        ],
                        [[u0, v], [u1, v], [u1, v], [u0, v]],
                    )
                };
                out.push(HeldQuad {
                    corners,
                    uv,
                    normal,
                    tint,
                });
            }
        }
    }
}

fn extrude_icon(atlas: &[u8], size: u32, icon: [f32; 3], tint: u8, out: &mut Vec<HeldQuad>) {
    let (ix, iy) = (icon[0] as u32, icon[1] as u32);
    let span = icon[2].max(1.0);
    let n = span as i32;
    let solid = |px: i32, py: i32| -> bool {
        if !(0..n).contains(&px) || !(0..n).contains(&py) {
            return false;
        }
        let at = (((iy + py as u32) * size + ix + px as u32) * 4 + 3) as usize;
        atlas.get(at).is_some_and(|a| *a > OPAQUE_ALPHA)
    };
    let corner = |x: f32, y: f32, z: f32| -> [f32; 3] { [x, y, z] };
    let (left, top) = (ix as f32, iy as f32);
    push_icon_faces([left, top, span], tint, out);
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

const ITEM_DEFINITIONS: &str = "assets/minecraft/items/";
const HELD_COLUMNS: u32 = 6;
/// Edge of the private texture atlas of a held 1.21 item, in pixels.
pub const HELD_ATLAS: u32 = HELD_COLUMNS * CELL;
const MAX_DEFINITION_DEPTH: u8 = 8;
/// The longest side the texture of an item in the world keeps. The first person shows [`ICON`].
pub const FINEST: u32 = 64;

/// The picture in another size, each texel one of its own, so that edges stay hard.
pub fn fitted(image: &Image, [width, height]: [u32; 2]) -> Image {
    if [image.width, image.height] == [width, height] {
        return image.clone();
    }
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let from =
                |at: u32, side: u32, of: u32| u64::from(at) * u64::from(side) / u64::from(of);
            let at = from(y, image.height, height) * u64::from(image.width)
                + from(x, image.width, width);
            let at = at as usize * 4;
            rgba.extend(image.rgba.get(at..at + 4).unwrap_or(&[0; 4]));
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

/// The private atlas of a sprite: a grid of cells, each for one texture with a texel around it.
struct Cells {
    cell: u32,
    rgba: Vec<u8>,
}

impl Cells {
    fn new(spans: impl Iterator<Item = u32>, finest: u32) -> Self {
        // In the size of the game's own textures the atlas is always as large.
        let largest = spans.max().filter(|_| finest > ICON).unwrap_or(ICON);
        let cell = CELL.max(largest + 2);
        let side = (HELD_COLUMNS * cell) as usize;
        Self {
            cell,
            rgba: vec![0; side * side * 4],
        }
    }

    fn side(&self) -> u32 {
        HELD_COLUMNS * self.cell
    }

    /// Puts a square texture into the cell `index`. Where its first texel is, and its side.
    fn put(&mut self, index: usize, image: &Image) -> [f32; 3] {
        let (index, span) = (index as u32, image.width);
        let (left, top) = (
            index % HELD_COLUMNS * self.cell,
            index / HELD_COLUMNS * self.cell,
        );
        let side = self.side();
        for y in 0..span + 2 {
            let sy = y.saturating_sub(1).min(span - 1);
            for x in 0..span + 2 {
                let sx = x.saturating_sub(1).min(span - 1);
                let from = (sy * span + sx) as usize * 4;
                let to = ((top + y) * side + left + x) as usize * 4;
                if let (Some(from), Some(to)) = (
                    image.rgba.get(from..from + 4),
                    self.rgba.get_mut(to..to + 4),
                ) {
                    to.copy_from_slice(from);
                }
            }
        }
        [(left + 1) as f32, (top + 1) as f32, span as f32]
    }

    fn into_image(self) -> Image {
        Image {
            width: self.side(),
            height: self.side(),
            rgba: self.rgba,
        }
    }
}

/// The side a texture of `side` texels has in the atlas: its own, or a half, a third and so on of
/// it, so that it is at most `finest`. Never less than the game's own.
fn span_of(side: u32, finest: u32) -> u32 {
    if finest <= ICON || side <= ICON {
        return ICON;
    }
    (side / side.div_ceil(finest)).max(ICON)
}

/// A texture (`minecraft:item/apple`) for a model, of an animated one its first frame, as a square
/// of the side it has in the atlas. A model may have 36 textures of 64 MiB each, so none of them
/// may stay in its own size until the last one is read.
fn model_texture(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    name: &str,
    finest: u32,
) -> Option<Image> {
    let (namespace, path) = name.split_once(':')?;
    let path = format!("assets/{namespace}/textures/{path}.png");
    let image = crate::decode_png(&read(&path)?).ok()?;
    if image.width == 0 || image.height == 0 {
        return None;
    }
    let meta = read(&format!("{path}.mcmeta"));
    // What is higher than wide and has no frames shows its first square.
    let [left, top, width, height] = meta.and_then(|meta| first_frame(&meta, &image)).unwrap_or([
        0,
        0,
        image.width,
        image.height.min(image.width),
    ]);
    // The model's faces map the whole frame, whatever its shape.
    let span = span_of(width.max(height), finest);
    let mut rgba = Vec::with_capacity((span * span * 4) as usize);
    for y in 0..span {
        let row = (top + y * height / span) as usize * image.width as usize;
        for x in 0..span {
            let at = (row + (left + x * width / span) as usize) * 4;
            rgba.extend(image.rgba.get(at..at + 4).unwrap_or(&[0; 4]));
        }
    }
    Some(Image {
        width: span,
        height: span,
        rgba,
    })
}

/// Where the first frame lies that an animation shows: left, top, width and height. Frames lie in
/// rows from the top left.
fn first_frame(meta: &[u8], image: &Image) -> Option<[u32; 4]> {
    let meta: Value = serde_json::from_slice(meta).ok()?;
    let animation = meta.get("animation")?;
    let number = |value: &Value| u32::try_from(value.as_u64()?).ok().filter(|n| *n > 0);
    let own = |key: &str| animation.get(key).and_then(number);
    let square = image.width.min(image.height);
    let (width, height) = match (own("width"), own("height")) {
        (None, None) => (square, square),
        (width, height) => (width.unwrap_or(image.width), height.unwrap_or(image.height)),
    };
    let columns = image.width / width;
    if columns == 0 || height > image.height {
        return None;
    }
    let first = animation.get("frames").and_then(|frames| frames.get(0));
    let index = first.and_then(|frame| frame.get("index").unwrap_or(frame).as_u64());
    let index = u32::try_from(index.unwrap_or(0)).ok()?;
    let top = u64::from(index / columns) * u64::from(height);
    Some(if top + u64::from(height) > u64::from(image.height) {
        [0, 0, width, height]
    } else {
        [index % columns * width, top as u32, width, height]
    })
}

/// `shop:item/sword` for a name with or without a namespace, if a file can have it.
fn full_id(name: &str) -> Option<String> {
    let (namespace, path) = name.split_once(':').unwrap_or(("minecraft", name));
    let fits = |part: &str, more: &[u8]| {
        let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b);
        !part.is_empty() && part.bytes().all(|b| plain(b) || more.contains(&b))
    };
    let folders = |path: &str| path.split('/').all(|part| !matches!(part, "" | "." | ".."));
    let safe = fits(namespace, b"") && folders(namespace) && fits(path, b"/") && folders(path);
    safe.then(|| format!("{namespace}:{path}"))
}

/// A 1.21 item baked for first person: its quads and the small texture atlas
/// they sample (`HELD_ATLAS` pixels square, RGBA).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldSprite {
    pub model: HeldModel,
    /// Set for items the game draws with an entity model (a skull) rather than quads of a model
    /// file: `model` then has no quads and only its displays.
    pub special: Option<SpecialItem>,
    pub atlas: Image,
    /// Where the item's and block's textures lie in `atlas`; empty when it holds an entity's.
    pub textures: Arc<[HeldTexture]>,
    /// The model's own first-person left-hand display, when it has one (`firstperson_lefthand`).
    pub first_person_left: Option<ItemDisplay>,
    pub contexts: Box<ContextDisplays>,
    /// The further models of a composite whose displays are not those above.
    pub more: Vec<MorePart>,
    /// The colour of the faces with [`TINT_STACK`] when the stack has none of its own.
    pub stack_colour: u32,
}

/// The displays of a model for every place it is shown in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Displays {
    pub third_person: ItemDisplay,
    /// The model's own left-hand entries, when it has them.
    pub third_person_left: Option<ItemDisplay>,
    pub first_person: ItemDisplay,
    pub first_person_left: Option<ItemDisplay>,
    pub head: ItemDisplay,
    pub gui: ItemDisplay,
    pub ground: ItemDisplay,
    pub fixed: ItemDisplay,
    pub on_shelf: ItemDisplay,
}

/// A further model of a composite: its quads are those from `first` to the next part.
#[derive(Debug, Clone, PartialEq)]
pub struct MorePart {
    pub first: usize,
    pub displays: Displays,
}

impl HeldSprite {
    /// The displays of the model, of a composite those of its first one.
    pub fn displays(&self) -> Displays {
        Displays {
            third_person: self.model.third_person,
            third_person_left: self.contexts.third_person_left,
            first_person: self.model.first_person,
            first_person_left: self.first_person_left,
            head: self.model.head,
            gui: self.contexts.gui,
            ground: self.contexts.ground,
            fixed: self.contexts.fixed,
            on_shelf: self.contexts.on_shelf,
        }
    }

    /// Every part's displays with its quads.
    pub fn parts(&self) -> impl Iterator<Item = (Displays, &[HeldQuad])> {
        let quads = &self.model.quads;
        let starts = self.more.iter().map(|part| part.first);
        let ends = starts.chain([quads.len()]);
        let displays = self.more.iter().map(|part| part.displays);
        let mut first = 0;
        [self.displays()]
            .into_iter()
            .chain(displays)
            .zip(ends)
            .map(move |(displays, end)| {
                let part = quads.get(first..end).unwrap_or_default();
                first = end;
                (displays, part)
            })
    }
}

/// One texture (`minecraft:item/apple`) in the atlas of a [`HeldSprite`]: its first texel and how
/// many it is drawn over.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldTexture {
    pub name: String,
    pub at: [f32; 2],
    pub span: f32,
}

/// The model's `ground`, `fixed`, `gui`, `on_shelf` and `thirdperson_lefthand` displays, for item
/// displays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContextDisplays {
    pub ground: ItemDisplay,
    pub fixed: ItemDisplay,
    pub gui: ItemDisplay,
    pub on_shelf: ItemDisplay,
    pub third_person_left: Option<ItemDisplay>,
}

/// An item drawn by a special renderer: what it draws and its display transforms for the contexts
/// the baked [`HeldModel`] does not carry.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecialItem {
    /// The special model's type, `head` or `player_head`, and for `head` its `kind` (`zombie`).
    pub kind: String,
    pub ground: ItemDisplay,
    pub fixed: ItemDisplay,
    pub gui: ItemDisplay,
    pub on_shelf: ItemDisplay,
}

fn without_namespace(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// The model an item definition (`items/<name>.json`) shows by default:
/// plain models, the fallback or first case of selects, conditions and range
/// dispatches, and the first part of composites. Special (entity-drawn)
/// models have none. With it comes the object that names it, which also lists its tints.
fn definition_model(value: &Value, depth: u8) -> Option<(&Value, &str)> {
    if depth > MAX_DEFINITION_DEPTH {
        return None;
    }
    match value.get("model") {
        Some(Value::String(model)) => return Some((value, model)),
        Some(nested @ Value::Object(_)) => {
            if let Some(model) = definition_model(nested, depth + 1) {
                return Some(model);
            }
        }
        _ => {}
    }
    for key in ["fallback", "on_false", "on_true"] {
        if let Some(model) = value
            .get(key)
            .and_then(|nested| definition_model(nested, depth + 1))
        {
            return Some(model);
        }
    }
    ["cases", "entries", "models"].iter().find_map(|key| {
        value
            .get(key)?
            .as_array()?
            .iter()
            .find_map(|entry| definition_model(entry, depth + 1))
    })
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'/'))
        && !name.contains("//")
}

/// Bakes the first-person model of a 1.21 item through `read`, which returns
/// the bytes of a jar file by path. Item textures come from the same jar.
/// `iron_boots|trim:minecraft:quartz` is a trimmed item, whose definition picks the model by the trim.
/// No texture is finer than `finest` texels.
fn bake_held_v774(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    item: &str,
    finest: u32,
) -> Option<HeldSprite> {
    if let Some(parts) = look_parts(item) {
        return bake_look(read, parts, finest);
    }
    let (item, trim) = match item.split_once("|trim:") {
        Some((item, trim)) => (item, Some(trim)),
        None => (item, None),
    };
    let item = without_namespace(item);
    if !safe_name(item) {
        return None;
    }
    // Shields have no model file; `shield_blocking` is the raised one.
    if matches!(item, "shield" | "shield_blocking") {
        return bake_shield(read, item == "shield_blocking");
    }
    // A trident in the hand is a model of its own, not the flat sprite of the slot.
    if matches!(item, "trident_in_hand" | "trident_throwing") {
        return bake_held_trident(read, item);
    }
    // A spear is a large sprite of its own in the hand and the usual flat one everywhere else,
    // which its definition lists as its fallback.
    if item.ends_with("_spear") || item.ends_with("_spear_in_hand") {
        return bake_model_v774(read, &format!("item/{item}"), finest);
    }
    // The models an item definition picks while its item is in use or loaded.
    if matches!(
        item,
        "bow_pulling_0"
            | "bow_pulling_1"
            | "bow_pulling_2"
            | "crossbow_pulling_0"
            | "crossbow_pulling_1"
            | "crossbow_pulling_2"
            | "crossbow_arrow"
            | "crossbow_firework"
            | "brush_brushing_0"
            | "brush_brushing_1"
            | "brush_brushing_2"
            | "fishing_rod_cast"
            | "elytra_broken"
            | "tooting_goat_horn"
            // Its definition lists the one in the hand as its fallback, like a spear's.
            | "spyglass"
            | "spyglass_in_hand"
    ) {
        return bake_model_v774(read, &format!("item/{item}"), finest);
    }
    let dyed_wolf = item == "wolf_armor_dyed";
    let item = if dyed_wolf { "wolf_armor" } else { item };
    let definition: Value =
        serde_json::from_slice(&read(&format!("{ITEM_DEFINITIONS}{item}.json"))?).ok()?;
    let model = definition.get("model");
    let special = model.and_then(|model| own_special(model, item, 0));
    if let Some(sprite) = special.and_then(|node| bake_special_head(read, node)) {
        return Some(sprite);
    }
    let dyed = crate::dyed_case(&definition).filter(|_| dyed_wolf);
    let trimmed = trim.and_then(|trim| crate::trimmed_case(&definition, trim));
    let picked = dyed.or(trimmed).unwrap_or(&definition);
    let (node, model) = definition_model(picked, 0)?;
    let mut sprite = bake_model_v774(read, model, finest)?;
    let tints = definition_tints(read, node);
    tint_faces(&mut sprite, &tints);
    Some(sprite)
}

/// Bakes the models a look lists into one sprite.
fn bake_look<'a>(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    parts: impl Iterator<Item = (&'a str, Vec<Option<u32>>)>,
    finest: u32,
) -> Option<HeldSprite> {
    let mut whole: Option<HeldSprite> = None;
    for (model, tints) in parts {
        if let Some(item) = model.strip_prefix('=') {
            match (&mut whole, bake_held_v774(read, item, finest)) {
                (None, baked) => whole = baked,
                (Some(whole), Some(baked)) => add_sprite(whole, baked),
                (Some(_), None) => {}
            }
            continue;
        }
        let baked = (model != MISSING_MODEL)
            .then(|| bake_model_with(read, model, true, finest))
            .flatten();
        let Some(mut sprite) = baked.or_else(missing_model) else {
            continue;
        };
        if sprite.model.quads.is_empty() {
            continue;
        }
        let shown = |quad: &HeldQuad| tints.get(usize::from(quad.tint)) != Some(&None);
        sprite.model.quads.retain(shown);
        let tints: Vec<Tint> = tints
            .into_iter()
            .map(|tint| Tint::Fixed(tint.unwrap_or(WHITE)))
            .collect();
        tint_faces(&mut sprite, &tints);
        match &mut whole {
            None => whole = Some(sprite),
            Some(whole) => add_sprite(whole, sprite),
        }
    }
    whole
}

/// A block with the missing texture on every side, without any display.
fn missing_model() -> Option<HeldSprite> {
    let face = r##"{"texture":"#all"}"##;
    let model = format!(
        r#"{{"textures":{{"all":"block/missing"}},"elements":[{{"from":[0,0,0],"to":[16,16,16],"faces":{{
            "down":{face},"up":{face},"north":{face},"south":{face},"west":{face},"east":{face}}}}}]}}"#
    );
    let mut read = |path: &str| {
        (path == "assets/minecraft/models/missing.json").then(|| model.clone().into_bytes())
    };
    bake_model_with(&mut read, "missing", true, ICON)
}

fn cell_side(atlas: &Image) -> u32 {
    atlas.width / HELD_COLUMNS
}

fn cell_of([x, y]: [f32; 2], side: u32) -> u32 {
    y as u32 / side * HELD_COLUMNS + x as u32 / side
}

fn cell_corner(cell: u32, side: u32) -> [u32; 2] {
    [cell % HELD_COLUMNS * side, cell / HELD_COLUMNS * side]
}

fn move_uv([x, y]: [f32; 2], from: [u32; 2], to: [u32; 2]) -> [f32; 2] {
    [
        x - from[0] as f32 + to[0] as f32,
        y - from[1] as f32 + to[1] as f32,
    ]
}

fn copy_cell(to: &mut Image, to_cell: u32, from: &Image, from_cell: u32) {
    let side = cell_side(from);
    let [from_x, from_y] = cell_corner(from_cell, side);
    let [to_x, to_y] = cell_corner(to_cell, cell_side(to));
    let len = side as usize * 4;
    for row in 0..side {
        let source = ((from_y + row) * from.width + from_x) as usize * 4;
        let target = ((to_y + row) * to.width + to_x) as usize * 4;
        to.rgba[target..target + len].copy_from_slice(&from.rgba[source..source + len]);
    }
}

/// Gives every cell of the atlas `side` texels, where it has fewer.
fn widen(sprite: &mut HeldSprite, side: u32) {
    let old = cell_side(&sprite.atlas);
    if old >= side {
        return;
    }
    let width = HELD_COLUMNS * side;
    let blank = Image {
        width,
        height: width,
        rgba: vec![0; (width * width * 4) as usize],
    };
    let atlas = std::mem::replace(&mut sprite.atlas, blank);
    for cell in 0..HELD_COLUMNS * HELD_COLUMNS {
        copy_cell(&mut sprite.atlas, cell, &atlas, cell);
    }
    let corners = |at: [f32; 2]| {
        let cell = cell_of(at, old);
        (cell_corner(cell, old), cell_corner(cell, side))
    };
    for quad in &mut sprite.model.quads {
        let (from, to) = corners(low_uv(quad));
        quad.uv = quad.uv.map(|uv| move_uv(uv, from, to));
    }
    let textures = sprite.textures.iter().map(|texture| {
        let (from, to) = corners(texture.at);
        HeldTexture {
            at: move_uv(texture.at, from, to),
            ..texture.clone()
        }
    });
    sprite.textures = textures.collect();
}

/// The first texel of a quad's texture.
fn low_uv(quad: &HeldQuad) -> [f32; 2] {
    quad.uv.iter().fold([f32::MAX; 2], |low, uv| {
        [low[0].min(uv[0]), low[1].min(uv[1])]
    })
}

/// Puts the quads of `more` with those of `whole`, and its textures into the free cells after
/// them. Quads whose texture finds no room are left out.
fn add_sprite(whole: &mut HeldSprite, more: HeldSprite) {
    // An entity's texture fills the whole atlas.
    if whole.special.is_some() {
        return;
    }
    let displays = more.displays();
    let last = whole.more.last().map(|part| part.displays);
    if last.unwrap_or_else(|| whole.displays()) != displays {
        whole.more.push(MorePart {
            first: whole.model.quads.len(),
            displays,
        });
    }
    widen(whole, cell_side(&more.atlas));
    let (side, from_side) = (cell_side(&whole.atlas), cell_side(&more.atlas));
    let used = |sprite: &HeldSprite| {
        let cell = cell_side(&sprite.atlas);
        let cells = sprite.model.quads.iter().map(|q| cell_of(low_uv(q), cell));
        cells.max().map_or(0, |last| last + 1)
    };
    let first = used(whole);
    let room = (HELD_COLUMNS * HELD_COLUMNS)
        .saturating_sub(first)
        .min(used(&more));
    for cell in 0..room {
        copy_cell(&mut whole.atlas, first + cell, &more.atlas, cell);
    }
    let moved = |cell: u32, uv: [f32; 2]| {
        let from = cell_corner(cell, from_side);
        move_uv(uv, from, cell_corner(first + cell, side))
    };
    whole
        .model
        .quads
        .extend(more.model.quads.into_iter().filter_map(|mut quad| {
            let cell = cell_of(low_uv(&quad), from_side);
            quad.uv = quad.uv.map(|uv| moved(cell, uv));
            (cell < room).then_some(quad)
        }));
    let textures = more.textures.iter().filter_map(|texture| {
        let cell = cell_of(texture.at, from_side);
        (cell < room).then(|| HeldTexture {
            at: moved(cell, texture.at),
            ..texture.clone()
        })
    });
    whole.textures = whole.textures.iter().cloned().chain(textures).collect();
}

const WHITE: u32 = 0xff_ffff;

/// What an item definition gives a tint index of its model.
enum Tint {
    Fixed(u32),
    /// The colour the stack itself carries (a potion's, a dye's), or this one.
    Stack(u32),
}

/// The tints an item definition lists, white where nobody can work out the colour here.
fn definition_tints(read: &mut dyn FnMut(&str) -> Option<Vec<u8>>, node: &Value) -> Vec<Tint> {
    let colour = |tint: &Value, key: &str| {
        let value = tint.get(key)?;
        match value.as_array() {
            Some(parts) => parts.iter().take(3).try_fold(0, |all, part| {
                Some(all << 8 | (part.as_f64()? * 255.0).round() as u32)
            }),
            None => value.as_i64().map(|value| value as u32 & WHITE),
        }
    };
    let tints = node.get("tints").and_then(Value::as_array);
    tints
        .into_iter()
        .flatten()
        .map(|tint| {
            let kind = tint.get("type").and_then(Value::as_str).unwrap_or_default();
            let default = || colour(tint, "default").unwrap_or(WHITE);
            match without_namespace(kind) {
                "constant" => Tint::Fixed(colour(tint, "value").unwrap_or(WHITE)),
                "grass" => {
                    let climate = |key| tint.get(key).and_then(Value::as_f64).unwrap_or(0.5);
                    let grass = grass_colour(read, climate("temperature"), climate("downfall"));
                    Tint::Fixed(grass.unwrap_or(WHITE))
                }
                "potion" | "dye" | "firework" => Tint::Stack(default()),
                _ => Tint::Fixed(default()),
            }
        })
        .collect()
}

/// The pixel of the grass colour map for a climate (Minecraft Wiki, "Block colors").
fn grass_colour(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    temperature: f64,
    downfall: f64,
) -> Option<u32> {
    let map = read("assets/minecraft/textures/colormap/grass.png")?;
    let map = crate::decode_png(&map).ok()?;
    let warm = temperature.clamp(0.0, 1.0);
    let wet = downfall.clamp(0.0, 1.0) * warm;
    let x = ((1.0 - warm) * 255.0) as usize;
    let y = ((1.0 - wet) * 255.0) as usize;
    let at = (y * map.width as usize + x) * 4;
    match map.rgba.get(at..at + 3)? {
        [red, green, blue] => Some(u32::from_be_bytes([0, *red, *green, *blue])),
        _ => None,
    }
}

/// Colours the cells of the atlas that faces with a fixed tint take their texture from, and marks
/// the faces that take the colour of the stack.
fn tint_faces(sprite: &mut HeldSprite, tints: &[Tint]) {
    let mut done = [false; (HELD_COLUMNS * HELD_COLUMNS) as usize];
    for quad in &mut sprite.model.quads {
        let index = usize::from(std::mem::replace(&mut quad.tint, TINT_NONE));
        let tint = match tints.get(index) {
            Some(Tint::Fixed(tint)) => tint,
            Some(Tint::Stack(default)) => {
                quad.tint = TINT_STACK;
                sprite.stack_colour = *default;
                continue;
            }
            None => continue,
        };
        let [x, y] = low_uv(quad);
        let cell = cell_side(&sprite.atlas);
        let (column, row) = (x as u32 / cell, y as u32 / cell);
        let Some(done) = done.get_mut((row * HELD_COLUMNS + column) as usize) else {
            continue;
        };
        if std::mem::replace(done, true) {
            continue;
        }
        let [_, red, green, blue] = tint.to_be_bytes();
        for y in row * cell..(row + 1) * cell {
            for x in column * cell..(column + 1) * cell {
                let at = (y * sprite.atlas.width + x) as usize * 4;
                let Some(pixel) = sprite.atlas.rgba.get_mut(at..at + 3) else {
                    continue;
                };
                for (channel, by) in pixel.iter_mut().zip([red, green, blue]) {
                    *channel = (u32::from(*channel) * u32::from(by) / 255) as u8;
                }
            }
        }
    }
}

/// The held trident: the display transforms of `item/trident_in_hand` or `item/trident_throwing`
/// and the trident's own texture at the corner of the sheet.
fn bake_held_trident(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    model: &str,
) -> Option<HeldSprite> {
    let model: Value = serde_json::from_slice(&read(&format!(
        "assets/minecraft/models/item/{model}.json"
    ))?)
    .ok()?;
    let texture = crate::decode_png(&read("assets/minecraft/textures/entity/trident.png")?).ok()?;
    if texture.width == 0 || texture.height == 0 {
        return None;
    }
    let texture = fitted(&texture, [32; 2]);
    let mut rgba = vec![0u8; (HELD_ATLAS * HELD_ATLAS * 4) as usize];
    let row = texture.width as usize * 4;
    for (y, from) in texture.rgba.chunks_exact(row).enumerate() {
        let at = y * HELD_ATLAS as usize * 4;
        rgba[at..at + row].copy_from_slice(from);
    }
    let display =
        |key: &str| ItemDisplay::from_json(model.get("display").and_then(|table| table.get(key)));
    Some(HeldSprite {
        textures: Arc::default(),
        stack_colour: WHITE,
        more: Vec::new(),
        model: HeldModel {
            quads: Vec::new(),
            block: false,
            frame_turned: false,
            third_person: display("thirdperson_righthand"),
            first_person: display("firstperson_righthand"),
            head: display("head"),
        },
        special: Some(SpecialItem {
            kind: "trident".to_string(),
            ground: display("ground"),
            fixed: display("fixed"),
            gui: display("gui"),
            on_shelf: display("on_shelf"),
        }),
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba,
        },
        first_person_left: model
            .get("display")
            .and_then(|table| table.get("firstperson_lefthand"))
            .map(|value| ItemDisplay::from_json(Some(value))),
        contexts: Box::new(ContextDisplays {
            ground: display("ground"),
            fixed: display("fixed"),
            gui: display("gui"),
            on_shelf: display("on_shelf"),
            third_person_left: model
                .get("display")
                .and_then(|table| table.get("thirdperson_lefthand"))
                .map(|value| ItemDisplay::from_json(Some(value))),
        }),
    })
}

/// The special model in an item definition that draws the item itself. A resource pack may have put
/// models of its own around it.
fn own_special<'a>(node: &'a Value, item: &str, depth: u8) -> Option<&'a Value> {
    if depth > MAX_DEFINITION_DEPTH {
        return None;
    }
    let kind = node.get("type").and_then(Value::as_str);
    if kind.map(without_namespace) == Some("special") {
        let drawn = special_item(node.get("model")?)?;
        return (without_namespace(&drawn) == item).then_some(node);
    }
    let inner = |node: &'a Value| own_special(node, item, depth + 1);
    let single = ["fallback", "on_false", "on_true"];
    let listed = ["cases", "entries", "models"];
    let listed = listed.iter().filter_map(|key| node.get(key)?.as_array());
    single
        .iter()
        .filter_map(|key| node.get(key))
        .chain(
            listed
                .flatten()
                .map(|entry| entry.get("model").unwrap_or(entry)),
        )
        .find_map(inner)
}

/// A skull item (`type: special` with a `head` or `player_head` model): no quads, the display
/// transforms of its `base` model (`item/template_skull`, `item/dragon_head`) and the kind.
fn bake_special_head(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    node: &Value,
) -> Option<HeldSprite> {
    let drawn = node.get("model")?;
    let kind = match without_namespace(drawn.get("type")?.as_str()?) {
        "player_head" => "player_head".to_string(),
        "head" => format!("head:{}", drawn.get("kind")?.as_str()?),
        _ => return None,
    };
    let mut sprite = bake_base_v774(read, node.get("base")?.as_str()?)?;
    let ContextDisplays {
        ground,
        fixed,
        gui,
        on_shelf,
        ..
    } = *std::mem::take(&mut sprite.contexts);
    sprite.special = Some(SpecialItem {
        kind,
        ground,
        fixed,
        gui,
        on_shelf,
    });
    Some(sprite)
}

/// A sprite with the displays of a model file and nothing to draw yet.
fn bake_base_v774(read: &mut dyn FnMut(&str) -> Option<Vec<u8>>, base: &str) -> Option<HeldSprite> {
    let mut chain: Vec<Value> = Vec::new();
    let mut next = Some(without_namespace(base).to_string());
    while let Some(path) = next.take() {
        if chain.len() >= MAX_PARENTS || !safe_name(&path) {
            break;
        }
        let model: Value =
            serde_json::from_slice(&read(&format!("assets/minecraft/models/{path}.json"))?).ok()?;
        next = model
            .get("parent")
            .and_then(Value::as_str)
            .map(|p| without_namespace(p).to_string());
        chain.push(model);
    }
    let own = |keys: &[&str]| {
        chain.iter().find_map(|m| {
            let table = m.get("display")?;
            keys.iter().find_map(|key| table.get(key))
        })
    };
    let display = |keys: &[&str]| ItemDisplay::from_json(own(keys));
    let left = |key: &str| own(&[key]).map(|value| ItemDisplay::from_json(Some(value)));
    Some(HeldSprite {
        textures: Arc::default(),
        stack_colour: WHITE,
        more: Vec::new(),
        model: HeldModel {
            quads: Vec::new(),
            block: true,
            frame_turned: false,
            third_person: display(&["thirdperson_righthand", "thirdperson"]),
            first_person: display(&["firstperson_righthand", "firstperson"]),
            head: display(&["head"]),
        },
        special: None,
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba: vec![0; (HELD_ATLAS * HELD_ATLAS * 4) as usize],
        },
        first_person_left: left("firstperson_lefthand"),
        contexts: Box::new(ContextDisplays {
            ground: display(&["ground"]),
            fixed: display(&["fixed"]),
            gui: display(&["gui"]),
            on_shelf: display(&["on_shelf"]),
            third_person_left: left("thirdperson_lefthand"),
        }),
    })
}

/// A model file (`block/hopper`) baked like a held item: its quads and the atlas of its textures.
fn bake_model_v774(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    model: &str,
    finest: u32,
) -> Option<HeldSprite> {
    bake_model_with(read, model, false, finest)
}

/// [`bake_model_v774`]; with `stand_in`, a texture that is not there shows the missing one instead
/// of leaving its faces out, and a model without any shape has no quads.
fn bake_model_with(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    model: &str,
    stand_in: bool,
    finest: u32,
) -> Option<HeldSprite> {
    let model = full_id(model)?;
    let mut model_json = |model: &str| -> Option<Arc<Value>> {
        let (namespace, path) = model.split_once(':')?;
        let bytes = read(&format!("assets/{namespace}/models/{path}.json"))?;
        serde_json::from_slice(&bytes).ok().map(Arc::new)
    };
    let mut chain = vec![model_json(&model)?];
    while chain.len() < MAX_PARENTS {
        let Some(parent) = chain
            .last()
            .and_then(|m| m.get("parent"))
            .and_then(Value::as_str)
        else {
            break;
        };
        match full_id(parent)?.as_str() {
            "minecraft:builtin/generated" => break,
            "minecraft:builtin/entity" => return None,
            parent => chain.push(model_json(parent)?),
        }
    }
    let mut textures = merged_textures(&chain);
    for value in textures.values_mut() {
        if !value.starts_with('#') {
            *value = full_id(value)?;
        }
    }
    let elements = chain
        .iter()
        .find_map(|m| m.get("elements").and_then(Value::as_array));
    let layers: Vec<&str> = (0..5)
        .map_while(|i| resolve(&textures, &format!("layer{i}")))
        .collect();
    let mut wanted: Vec<&str> = Vec::new();
    match elements {
        Some(elements) => {
            for face in elements
                .iter()
                .filter_map(|e| e.get("faces")?.as_object())
                .flat_map(|faces| faces.values())
            {
                if let Some(texture) = face
                    .get("texture")
                    .and_then(Value::as_str)
                    .and_then(|t| resolve(&textures, t))
                    && !wanted.contains(&texture)
                {
                    wanted.push(texture);
                }
            }
        }
        None => {
            for layer in &layers {
                if !wanted.contains(layer) {
                    wanted.push(layer);
                }
            }
        }
    }
    let faceless = |element: &Value| {
        let faces = element.get("faces").and_then(Value::as_object);
        faces.is_none_or(serde_json::Map::is_empty)
    };
    let blank =
        stand_in && elements.map_or(layers.is_empty(), |elements| elements.iter().all(faceless));
    if wanted.is_empty() && !blank || wanted.len() > (HELD_COLUMNS * HELD_COLUMNS) as usize {
        return None;
    }
    // The spears' in-hand textures are twice the usual size, and only they keep it in the first
    // person: whoever reads an item's icon from the sheet takes 16 by 16.
    let large = elements.is_none() && wanted.len() == 1 && model.ends_with("_spear_in_hand");
    let finest = if large { finest.max(2 * ICON) } else { finest };
    let images: Vec<Option<Image>> = wanted
        .iter()
        .map(|name| {
            (!stand_in || is_model_texture(name))
                .then(|| model_texture(read, name, finest))
                .flatten()
                .or_else(|| stand_in.then(missing_texture))
        })
        .collect();
    let spans = images.iter().flatten().map(|image| image.width);
    let mut cells = if large && finest == 2 * ICON {
        Cells::new(std::iter::empty(), ICON)
    } else {
        Cells::new(spans, finest)
    };
    let mut icons = HashMap::new();
    let mut held_textures = Vec::new();
    for (index, (name, image)) in wanted.iter().zip(&images).enumerate() {
        let Some(image) = image else {
            continue;
        };
        let icon = cells.put(index, image);
        icons.insert((*name).to_string(), icon);
        held_textures.push(HeldTexture {
            name: (*name).to_string(),
            at: [icon[0], icon[1]],
            span: icon[2],
        });
    }
    let atlas = cells.into_image();
    let mut quads = Vec::new();
    match elements {
        Some(elements) => {
            for element in elements {
                bake_held_element(element, &textures, &icons, ICON as f32, &mut quads);
            }
        }
        None => {
            for (index, layer) in layers.iter().enumerate() {
                if let Some(icon) = icons.get(*layer) {
                    let extrude = if finest > 2 * ICON && icon[2] > ICON as f32 {
                        extrude_outline
                    } else {
                        extrude_icon
                    };
                    extrude(&atlas.rgba, atlas.width, *icon, index as u8, &mut quads);
                }
            }
        }
    }
    if quads.is_empty() && !blank {
        return None;
    }
    let display = |keys: [&str; 2]| {
        ItemDisplay::from_json(chain.iter().find_map(|m| {
            let table = m.get("display")?;
            keys.iter().find_map(|key| table.get(key))
        }))
    };
    let contexts = Box::new(ContextDisplays {
        ground: display(["ground", "ground"]),
        fixed: display(["fixed", "fixed"]),
        gui: display(["gui", "gui"]),
        on_shelf: display(["on_shelf", "on_shelf"]),
        third_person_left: chain
            .iter()
            .find_map(|m| m.get("display")?.get("thirdperson_lefthand"))
            .map(|value| ItemDisplay::from_json(Some(value))),
    });
    Some(HeldSprite {
        textures: held_textures.into(),
        stack_colour: WHITE,
        more: Vec::new(),
        contexts,
        model: HeldModel {
            quads,
            block: elements.is_some(),
            frame_turned: false,
            third_person: display(["thirdperson_righthand", "thirdperson"]),
            first_person: display(["firstperson_righthand", "firstperson"]),
            head: display(["head", "head"]),
        },
        atlas,
        special: None,
        first_person_left: chain
            .iter()
            .find_map(|m| m.get("display")?.get("firstperson_lefthand"))
            .map(|value| ItemDisplay::from_json(Some(value))),
    })
}

/// A block state (`blockstates/<name>.json`, its variants or parts picked by `properties`) baked
/// like a held item, with the turns the block state gives its models.
fn bake_state_v774(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    block: &str,
    properties: &[(&str, &str)],
    choice: usize,
    finest: u32,
) -> Option<HeldSprite> {
    let block = without_namespace(block);
    if !safe_name(block) {
        return None;
    }
    let state = Blockstate::parse(&read(&blockstate_path(block))?)?;
    let mut variants = state.resolve(properties);
    if choice > 0
        && let Some(parts) = state.choices(properties)
        && let Some(&(_, picked)) = parts.first().and_then(|part| part.get(choice))
        && let Some(first) = variants.first_mut()
    {
        *first = picked;
    }
    let baked = bake_variants(read, &variants)?;
    let tint = default_block_tint(block, properties);
    let mut wanted: Vec<(&str, bool)> = Vec::new();
    for quad in &baked.quads {
        let key = (quad.texture.as_str(), quad.tint_index >= 0);
        if !wanted.contains(&key) {
            wanted.push(key);
        }
    }
    if wanted.is_empty() || wanted.len() > (HELD_COLUMNS * HELD_COLUMNS) as usize {
        return None;
    }
    let mut images = Vec::with_capacity(wanted.len());
    for &(name, tinted) in &wanted {
        let image = safe_name(name)
            .then(|| model_texture(read, &format!("minecraft:block/{name}"), finest))
            .flatten();
        images.push(image.map(|mut image| {
            if let Some(colour) = tint.filter(|_| tinted) {
                for texel in image.rgba.as_chunks_mut::<4>().0 {
                    for (channel, factor) in texel.iter_mut().zip(colour) {
                        *channel = (u16::from(*channel) * u16::from(factor) / 255) as u8;
                    }
                }
            }
            image
        }));
    }
    let spans = images.iter().flatten().map(|image| image.width);
    let mut cells = Cells::new(spans, finest);
    let icons: Vec<Option<[f32; 3]>> = images
        .iter()
        .enumerate()
        .map(|(index, image)| {
            let image = image.as_ref()?;
            Some(cells.put(index, image))
        })
        .collect();
    let textures = wanted.iter().zip(&icons).filter_map(|((name, _), icon)| {
        let [x, y, span] = (*icon)?;
        Some(HeldTexture {
            name: format!("minecraft:block/{name}"),
            at: [x, y],
            span,
        })
    });
    let textures: Arc<[HeldTexture]> = textures.collect();
    let quads: Vec<HeldQuad> = baked
        .quads
        .iter()
        .filter_map(|quad| {
            let key = (quad.texture.as_str(), quad.tint_index >= 0);
            let icon = (*icons.get(wanted.iter().position(|w| *w == key)?)?)?;
            let d = lit_side(quad);
            // The held quads go round the other way from the block baker's.
            let order = [0, 3, 2, 1];
            Some(HeldQuad {
                corners: order.map(|i| quad.positions[i].map(|v| v / 16.0)),
                uv: order.map(|i| {
                    let [u, v] = quad.uvs[i].map(|c| c.clamp(0.0, 16.0) / 16.0 * icon[2]);
                    [icon[0] + u, icon[1] + v]
                }),
                normal: d,
                tint: TINT_NONE,
            })
        })
        .collect();
    if quads.is_empty() {
        return None;
    }
    Some(HeldSprite {
        textures,
        stack_colour: WHITE,
        more: Vec::new(),
        model: HeldModel {
            quads,
            block: true,
            frame_turned: false,
            third_person: ItemDisplay::default(),
            first_person: ItemDisplay::default(),
            head: ItemDisplay::default(),
        },
        atlas: cells.into_image(),
        special: None,
        first_person_left: None,
        contexts: Box::default(),
    })
}

/// The side a face is lit from. Half way between two sides the real client takes the one along z: both
/// planes of a poppy and a sugar cane are as bright as a face to the north or the south, front and back, in
/// eight turns (`1.21.11-shots-carried/cross_sides`, oracle run 52306416297).
fn lit_side(quad: &crate::block_models::BakedQuad) -> [f32; 3] {
    let side = quad.normal.normal();
    let [a, b, c, _] = quad.positions;
    let along = |i: usize| (b[i] - a[i], c[i] - a[i]);
    let ((bx, cx), (by, cy), (bz, cz)) = (along(0), along(1), along(2));
    let (x, z) = (by * cz - bz * cy, bx * cy - by * cx);
    if side[0] == 0.0 || z.abs() < x.abs() * 0.999 {
        return side;
    }
    [0.0, 0.0, (z * x * side[0]).signum()]
}

/// The colour a tinted face has away from any biome: the grass and leaves of the block's inventory icon
/// (Minecraft Wiki, "Block colors"), and none for a sugar cane, whose texture is green itself. The lily pad's
/// is in the game's own item file. All of them agree with `1.21.11-shots-carried/state_tints` (oracle run
/// 52306416297).
fn default_block_tint(block: &str, properties: &[(&str, &str)]) -> Option<[u8; 3]> {
    let property = |key: &str| Some(properties.iter().find(|(name, _)| *name == key)?.1);
    if let Some(colour) = state_tint(block, property) {
        let [_, rgb @ ..] = colour.to_be_bytes();
        return Some(rgb);
    }
    Some(match block {
        "grass_block" | "short_grass" | "tall_grass" | "fern" | "large_fern" | "potted_fern"
        | "bush" => [0x7c, 0xbd, 0x6b],
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves" | "vine"
        | "mangrove_leaves" => [0x48, 0xb5, 0x18],
        "birch_leaves" => [0x80, 0xa7, 0x55],
        "spruce_leaves" => [0x61, 0x99, 0x61],
        "lily_pad" => [0x71, 0xc3, 0x5c],
        _ => return None,
    })
}

/// The shield is drawn by its own renderer, not from a model file: a plate and a handle with the
/// texture's layout (the plate's front and back faces side by side, the handle's net after them).
/// Only the base shield texture is used, without banner patterns.
fn bake_shield(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    blocking: bool,
) -> Option<HeldSprite> {
    let texture = crate::decode_png(&read(
        "assets/minecraft/textures/entity/shield_base_nopattern.png",
    )?)
    .ok()?;
    if texture.width == 0 || texture.height == 0 {
        return None;
    }
    let texture = fitted(&texture, [64; 2]);
    let mut rgba = vec![0u8; (HELD_ATLAS * HELD_ATLAS * 4) as usize];
    for y in 0..64usize {
        let from = y * 64 * 4;
        let to = y * HELD_ATLAS as usize * 4;
        rgba[to..to + 64 * 4].copy_from_slice(&texture.rgba[from..from + 64 * 4]);
    }
    let model: Value = serde_json::from_slice(&read(&format!(
        "{ITEM_MODELS}{}.json",
        if blocking {
            "shield_blocking"
        } else {
            "shield"
        }
    ))?)
    .ok()?;
    let display = |key: &str| model.get("display").and_then(|d| d.get(key));
    // Boxes of the entity model in its own pixel units (x right, y down, z toward the viewer):
    // origin, size and the texture corner they unfold from.
    let boxes: [([f32; 3], [f32; 3], [f32; 2]); 2] = [
        ([-6.0, -11.0, -2.0], [12.0, 22.0, 1.0], [0.0, 0.0]),
        ([-1.0, -3.0, -1.0], [2.0, 6.0, 6.0], [26.0, 0.0]),
    ];
    let mut quads = Vec::new();
    for (origin, size, uv) in boxes {
        push_box(origin, size, uv, &mut quads);
    }
    Some(HeldSprite {
        textures: Arc::default(),
        stack_colour: WHITE,
        more: Vec::new(),
        model: HeldModel {
            quads,
            block: true,
            frame_turned: false,
            third_person: ItemDisplay::from_json(display("thirdperson_righthand")),
            first_person: ItemDisplay::from_json(display("firstperson_righthand")),
            head: ItemDisplay::default(),
        },
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba,
        },
        special: None,
        first_person_left: display("firstperson_lefthand").map(|v| ItemDisplay::from_json(Some(v))),
        contexts: Box::new(ContextDisplays {
            ground: ItemDisplay::from_json(display("ground")),
            fixed: ItemDisplay::from_json(display("fixed")),
            gui: ItemDisplay::from_json(display("gui")),
            on_shelf: ItemDisplay::from_json(display("on_shelf")),
            third_person_left: display("thirdperson_lefthand")
                .map(|v| ItemDisplay::from_json(Some(v))),
        }),
    })
}

/// The six faces of an entity-model box as held quads. The renderer turns the model over
/// (scale 1, -1, -1) and a pixel is 1/16, so a point (x, y, z) lands at (x, -y, -z) / 16.
fn push_box(origin: Vec3, size: Vec3, uv: [f32; 2], out: &mut Vec<HeldQuad>) {
    let (x0, y0, z0) = (origin[0], origin[1], origin[2]);
    let (x1, y1, z1) = (x0 + size[0], y0 + size[1], z0 + size[2]);
    let [u, v] = uv;
    let (w, h, d) = (size[0], size[1], size[2]);
    let p = |x: f32, y: f32, z: f32| [x, y, z];
    let faces: [([Vec3; 4], [f32; 4], Vec3); 6] = [
        (
            [p(x0, y0, z0), p(x1, y0, z0), p(x1, y1, z0), p(x0, y1, z0)],
            [u + d, v + d, u + d + w, v + d + h],
            [0.0, 0.0, -1.0],
        ),
        (
            [p(x1, y0, z1), p(x0, y0, z1), p(x0, y1, z1), p(x1, y1, z1)],
            [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + h],
            [0.0, 0.0, 1.0],
        ),
        (
            [p(x0, y0, z1), p(x0, y0, z0), p(x0, y1, z0), p(x0, y1, z1)],
            [u, v + d, u + d, v + d + h],
            [-1.0, 0.0, 0.0],
        ),
        (
            [p(x1, y0, z0), p(x1, y0, z1), p(x1, y1, z1), p(x1, y1, z0)],
            [u + d + w, v + d, u + 2.0 * d + w, v + d + h],
            [1.0, 0.0, 0.0],
        ),
        (
            [p(x0, y0, z1), p(x1, y0, z1), p(x1, y0, z0), p(x0, y0, z0)],
            [u + d, v, u + d + w, v + d],
            [0.0, -1.0, 0.0],
        ),
        (
            [p(x0, y1, z0), p(x1, y1, z0), p(x1, y1, z1), p(x0, y1, z1)],
            [u + d + w, v, u + d + 2.0 * w, v + d],
            [0.0, 1.0, 0.0],
        ),
    ];
    for (corners, [u0, v0, u1, v1], normal) in faces {
        out.push(HeldQuad {
            corners: corners.map(|c| [c[0] / 16.0, -c[1] / 16.0, -c[2] / 16.0]),
            uv: [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            normal: [normal[0], -normal[1], -normal[2]],
            tint: TINT_NONE,
        });
    }
}

impl VersionJar {
    /// The model of a block state, the `choice`th of those a block's position picks between. No
    /// texture is finer than `finest` texels.
    pub fn held_choice_v774(
        &mut self,
        block: &str,
        properties: &[(&str, &str)],
        choice: usize,
        finest: u32,
    ) -> Option<HeldSprite> {
        let read = &mut |path: &str| self.read(path).ok();
        bake_state_v774(read, block, properties, choice, finest)
    }

    /// The first-person model of a 1.21 item (`minecraft:apple` or `apple`),
    /// or `None` for items drawn by special renderers and unknown items.
    pub fn held_item_v774(&mut self, item: &str, finest: u32) -> Option<HeldSprite> {
        let mut read = |path: &str| self.read(path).ok();
        bake_held_v774(
            &mut |path| crate::read_with_trims(&mut read, path),
            item,
            finest,
        )
    }

    /// A sprite with the displays of a model file and nothing to draw yet, for an item whose shape
    /// is in no model file.
    pub fn held_base_v774(&mut self, base: &str) -> Option<HeldSprite> {
        bake_base_v774(&mut |path| self.read(path).ok(), base)
    }

    /// A model file of the jar (`block/hopper`) baked the same way, for blocks an entity carries.
    pub fn held_model_v774(&mut self, model: &str, finest: u32) -> Option<HeldSprite> {
        bake_model_v774(&mut |path| self.read(path).ok(), model, finest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture whose texels all differ, with a hole and a notch in its outline.
    fn blade(width: u32, height: u32) -> Image {
        let texel = |x: u32, y: u32| {
            let hole = (width / 4..width / 2).contains(&x) && y == x;
            let notch = x > width * 3 / 4 && y > height * 2 / 3;
            [x as u8, y as u8, 7, if hole || notch { 0 } else { 255 }]
        };
        let texels = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        Image {
            width,
            height,
            rgba: texels.flat_map(|(x, y)| texel(x, y)).collect(),
        }
    }

    /// Files of a pack that replaces the picture and the model of an apple.
    fn pack(picture: &Image, meta: Option<&str>) -> HashMap<String, Vec<u8>> {
        let generated = r#"{"parent":"builtin/generated"}"#;
        let files = [
            (
                "minecraft/items/apple.json",
                r#"{"model":{"type":"model","model":"shop:item/fruit"}}"#,
            ),
            (
                "shop/models/item/fruit.json",
                r#"{"parent":"minecraft:item/generated","textures":{"layer0":"shop:item/fruit"}}"#,
            ),
            ("minecraft/models/item/generated.json", generated),
        ];
        let mut files: HashMap<String, Vec<u8>> = files
            .map(|(name, text)| (format!("assets/{name}"), text.into()))
            .into();
        let path = "assets/shop/textures/item/fruit.png";
        files.insert(path.into(), crate::encode_png(picture).unwrap());
        if let Some(meta) = meta {
            files.insert(format!("{path}.mcmeta"), meta.into());
        }
        files
    }

    fn baked(files: &HashMap<String, Vec<u8>>, finest: u32) -> HeldSprite {
        bake_held_v774(
            &mut |path| files.get(path).cloned(),
            "minecraft:apple",
            finest,
        )
        .unwrap()
    }

    #[test]
    fn a_pack_may_have_textures_of_any_size_and_models_of_its_own() {
        for (side, shown) in [
            (8, 16),
            (16, 16),
            (24, 24),
            (32, 32),
            (64, 64),
            (100, 50),
            (128, 64),
            (512, 64),
        ] {
            let sprite = baked(&pack(&blade(side, side), None), FINEST);
            let texture = &sprite.textures[0];
            assert_eq!(
                (texture.name.as_str(), texture.span),
                ("shop:item/fruit", shown as f32),
                "{side}"
            );
            // The middle texel of the picture lies in the middle of its place.
            let at = |i: usize| texture.at[i] as u32 + shown / 2;
            let texel = ((at(1) * sprite.atlas.width + at(0)) * 4) as usize;
            assert_eq!(
                sprite.atlas.rgba[texel],
                (shown / 2 * side / shown) as u8,
                "{side}"
            );
            // The first person keeps the size of the game's own.
            let held = baked(&pack(&blade(side, side), None), ICON);
            assert_eq!(
                (held.textures[0].span, held.atlas.width),
                (ICON as f32, HELD_ATLAS)
            );
        }
    }

    /// A small file can hold a very large picture, and a model can have 36 of them.
    #[test]
    fn a_texture_is_made_small_before_the_next_one_is_read() {
        let plain = |width: u32, height: u32| Image {
            width,
            height,
            rgba: [9, 8, 7, 255].repeat((width * height) as usize),
        };
        let strip = r#"{"animation":{"width":1,"height":4096}}"#;
        for (picture, meta) in [
            (plain(4096, 4096), None),
            (plain(1, 4096), Some(strip)),
            (plain(4096, 1), Some(r#"{"animation":{"width":4096}}"#)),
        ] {
            let files = pack(&picture, meta);
            for finest in [ICON, 2 * ICON, FINEST] {
                let read = &mut |path: &str| files.get(path).cloned();
                let image = model_texture(read, "shop:item/fruit", finest).unwrap();
                assert_eq!([image.width, image.height], [finest; 2]);
                assert_eq!(
                    image.rgba,
                    [9, 8, 7, 255].repeat((finest * finest) as usize)
                );
            }
        }
        // As many as a model may have.
        let mut files = pack(&plain(1024, 1024), None);
        let picture = files["assets/shop/textures/item/fruit.png"].clone();
        let mut textures = serde_json::Map::new();
        for n in 0..36 {
            let path = format!("assets/shop/textures/item/fruit_{n}.png");
            files.insert(path, picture.clone());
            textures.insert(n.to_string(), format!("shop:item/fruit_{n}").into());
        }
        let element = |n: u32| {
            serde_json::json!({
                "from": [0, 0, 0],
                "to": [16, 16, 16],
                "faces": { "north": { "texture": format!("#{n}") } },
            })
        };
        let elements: Vec<_> = (0..36).map(element).collect();
        let model = serde_json::json!({ "textures": textures, "elements": elements });
        let path = "assets/shop/models/item/fruit.json";
        files.insert(path.into(), model.to_string().into());
        let sprite = baked(&files, FINEST);
        assert_eq!(sprite.atlas.width, HELD_COLUMNS * (FINEST + 2));
        assert_eq!(sprite.textures.len(), 36);
        assert!(sprite.textures.iter().all(|texture| texture.span == 64.0));
    }

    #[test]
    fn an_animated_texture_shows_the_first_frame_of_its_list() {
        let strip = blade(16, 64);
        let top = |meta: &str| {
            let sprite = baked(&pack(&strip, Some(meta)), FINEST);
            let [x, y] = sprite.textures[0].at.map(|c| c as u32);
            sprite.atlas.rgba[((y * sprite.atlas.width + x) * 4 + 1) as usize]
        };
        assert_eq!(top(r#"{"animation":{"frametime":2}}"#), 0);
        assert_eq!(top(r#"{"animation":{"frames":[2,0]}}"#), 32);
        assert_eq!(
            top(r#"{"animation":{"frames":[{"index":3,"time":4}]}}"#),
            48
        );
        assert_eq!(
            top(r#"{"animation":{"width":8,"height":8,"frames":[1]}}"#),
            0
        );
        // Frames that are not there.
        assert_eq!(top(r#"{"animation":{"frames":[99999999]}}"#), 0);
        assert_eq!(top(r#"{"animation":{"height":4000000000}}"#), 0);
    }

    #[test]
    fn the_outline_has_the_edges_of_every_texel_in_fewer_faces() {
        let image = blade(24, 24);
        let icon = [0.0, 0.0, 24.0];
        let (mut texels, mut pieces) = (Vec::new(), Vec::new());
        extrude_icon(&image.rgba, 24, icon, 0, &mut texels);
        extrude_outline(&image.rgba, 24, icon, 0, &mut pieces);
        assert_eq!(texels[..2], pieces[..2]);
        assert!(pieces.len() * 3 < texels.len());
        // Every edge of a texel lies on one piece that looks the same way and has its colour there.
        let middle =
            |points: [[f32; 3]; 4]| [0, 1].map(|i| points.iter().map(|p| p[i]).sum::<f32>() / 4.0);
        for texel in &texels[2..] {
            let [x, y] = middle(texel.corners);
            let along = usize::from(texel.normal[0] != 0.0);
            let holds = pieces[2..].iter().filter(|piece| {
                let range = |i: usize| {
                    let of = |pick: fn(f32, f32) -> f32| {
                        piece
                            .corners
                            .map(|c| c[i])
                            .into_iter()
                            .reduce(pick)
                            .unwrap()
                    };
                    of(f32::min) - 1e-4..=of(f32::max) + 1e-4
                };
                let uv = piece.uv.map(|uv| uv[along]);
                let (low, high) = (uv[0].min(uv[2]), uv[0].max(uv[2]));
                piece.normal == texel.normal
                    && range(0).contains(&x)
                    && range(1).contains(&y)
                    && piece.uv[0][1 - along] == texel.uv[0][1 - along]
                    && (low..high).contains(&texel.uv[0][along])
            });
            assert_eq!(holds.count(), 1, "{texel:?}");
        }
    }

    #[test]
    fn names_that_leave_their_folder_are_no_files() {
        assert_eq!(full_id("apple").as_deref(), Some("minecraft:apple"));
        assert_eq!(
            full_id("shop:item/a-1.b").as_deref(),
            Some("shop:item/a-1.b")
        );
        for name in [
            "", "../a", "a/../b", "a//b", "..:a", ":a", "a:", "A", "a\\b", "a:b:c",
        ] {
            assert_eq!(full_id(name), None, "{name}");
        }
    }

    #[test]
    fn a_look_joins_models_of_any_namespace_and_colours_each() {
        let flat = |texture: &str| {
            format!(
                r#"{{"parent":"minecraft:item/generated","textures":{{"layer0":"{texture}"}}}}"#
            )
        };
        let large = r#"{"parent":"shop:item/a","display":{"head":{"scale":[2,2,2]}}}"#;
        let files = HashMap::from([
            ("assets/shop/models/item/large.json", large.to_string()),
            ("assets/shop/models/item/a.json", flat("shop:item/a")),
            ("assets/minecraft/models/item/b.json", flat("item/b")),
            (
                "assets/minecraft/models/item/generated.json",
                r#"{"parent":"builtin/generated"}"#.to_string(),
            ),
            (
                "assets/shop/models/blank.json",
                r#"{"elements":[]}"#.to_string(),
            ),
            (
                "assets/shop/models/orphan.json",
                r#"{"parent":"shop:nowhere"}"#.to_string(),
            ),
        ]);
        let png = crate::encode_png(&Image {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        })
        .unwrap();
        let mut read = |path: &str| {
            let picture = path.ends_with("textures/item/a.png") || path.ends_with("item/b.png");
            files
                .get(path)
                .map(|json| json.clone().into_bytes())
                .or_else(|| picture.then(|| png.clone()))
        };
        let look = "look:shop:item/a#ff0000+minecraft:item/b#0000ff";
        let sprite = bake_held_v774(&mut read, look, ICON).unwrap();
        let names: Vec<&str> = sprite.textures.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["shop:item/a", "minecraft:item/b"]);
        let colour_at = |[x, y]: [f32; 2]| {
            let at = (y as u32 * HELD_ATLAS + x as u32) as usize * 4;
            [0, 1, 2].map(|channel| sprite.atlas.rgba[at + channel])
        };
        assert_eq!(colour_at(sprite.textures[0].at), [255, 0, 0]);
        assert_eq!(colour_at(sprite.textures[1].at), [0, 0, 255]);
        let half = sprite.model.quads.len() / 2;
        for (first, second) in sprite.model.quads[..half]
            .iter()
            .zip(&sprite.model.quads[half..])
        {
            assert_eq!(first.corners, second.corners);
            assert_eq!(colour_at(low_uv(first)), [255, 0, 0]);
            assert_eq!(colour_at(low_uv(second)), [0, 0, 255]);
        }
        assert!(sprite.more.is_empty(), "both are shown the same way");
        let look = "look:shop:item/a+shop:item/large+shop:item/large";
        let sprite = bake_held_v774(&mut read, look, ICON).unwrap();
        let heads: Vec<_> = sprite
            .parts()
            .map(|(displays, quads)| (displays.head.scale, quads.len()))
            .collect();
        assert_eq!(heads, [([1.0; 3], half), ([2.0; 3], 2 * half)]);
        assert!(bake_held_v774(&mut read, "look:", ICON).is_none());
        let lost = bake_held_v774(&mut read, "look:minecraft:builtin/missing", ICON).unwrap();
        assert_eq!(lost.model.quads.len(), 6);
        assert!(bake_held_v774(&mut read, "look:shop:blank", ICON).is_none());
        let beside = bake_held_v774(&mut read, "look:shop:blank+shop:item/a", ICON).unwrap();
        assert_eq!(beside.model.quads.len(), half);
        let orphan = bake_held_v774(&mut read, "look:shop:orphan", ICON).unwrap();
        assert_eq!(orphan, lost);
        let at = |[x, y]: [f32; 2]| (y as u32 * HELD_ATLAS + x as u32) as usize * 4;
        let first = at(lost.textures[0].at);
        assert_eq!(lost.atlas.rgba[first..first + 4], [0, 0, 0, 255]);
        assert_eq!(lost.atlas.rgba[first + 32..first + 36], [248, 0, 248, 255]);
        let many = format!("look:{}", vec!["shop:item/a"; 40].join("+"));
        let sprite = bake_held_v774(&mut read, &many, ICON).unwrap();
        assert_eq!(
            sprite.textures.len(),
            (HELD_COLUMNS * HELD_COLUMNS) as usize
        );
    }

    #[test]
    fn a_block_state_takes_its_variant_and_turns_it() {
        let files = [
            (
                "assets/minecraft/blockstates/oak_slab.json",
                r#"{"variants":{"type=bottom":{"model":"block/slab"},"type=top":{"model":"block/slab","x":180}}}"#,
            ),
            (
                "assets/minecraft/models/block/slab.json",
                r##"{"textures":{"all":"block/oak_planks"},"elements":[{"from":[0,0,0],"to":[16,8,16],"faces":{"up":{"texture":"#all"}}}]}"##,
            ),
        ];
        let png = crate::encode_png(&Image {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        })
        .unwrap();
        let mut read = |path: &str| {
            if path == "assets/minecraft/textures/block/oak_planks.png" {
                return Some(png.clone());
            }
            files
                .iter()
                .find(|(name, _)| *name == path)
                .map(|(_, json)| json.as_bytes().to_vec())
        };
        let face = |sprite: HeldSprite| {
            let quad = &sprite.model.quads[0];
            (quad.corners[0][1], quad.normal[1])
        };
        let bottom =
            bake_state_v774(&mut read, "oak_slab", &[("type", "bottom")], 0, ICON).unwrap();
        let top = bake_state_v774(&mut read, "oak_slab", &[("type", "top")], 0, ICON).unwrap();
        assert_eq!(face(bottom), (0.5, 1.0));
        assert_eq!(face(top), (0.5, -1.0));
    }

    /// 1.21.11 turns an element about x, then y, then z.
    #[test]
    fn an_element_of_a_look_turns_about_three_axes() {
        let model = r##"{"textures":{"t":"shop:item/a"},"elements":[{
            "from":[8,0,8],"to":[8,8,16],
            "rotation":{"origin":[8,8,8],"x":90,"y":90,"z":30},
            "faces":{"east":{"texture":"#t"}}
        }]}"##;
        let png = crate::encode_png(&Image {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        })
        .unwrap();
        let mut read = |path: &str| match path {
            "assets/shop/models/item/a.json" => Some(model.as_bytes().to_vec()),
            "assets/shop/textures/item/a.png" => Some(png.clone()),
            _ => None,
        };
        let sprite = bake_held_v774(&mut read, "look:shop:item/a", ICON).unwrap();
        let (sin, cos) = 30f32.to_radians().sin_cos();
        let corners = sprite.model.quads[0].corners;
        for want in [
            [0.0, 0.0],
            [-cos, -sin],
            [sin, -cos],
            [sin - cos, -sin - cos],
        ] {
            let want = [0.5 + want[0] / 2.0, 0.5 + want[1] / 2.0, 0.5];
            let near = |p: &[f32; 3]| (0..3).all(|i| (p[i] - want[i]).abs() < 1e-4);
            assert!(corners.iter().any(near), "{want:?} {corners:?}");
        }
    }

    /// The recorded brightness of both planes of a poppy in eight turns is that of a face along z
    /// (`1.21.11-shots-carried/cross_sides`, oracle run 52306416297).
    #[test]
    fn crossed_planes_are_lit_like_a_face_along_z() {
        let plane = |from: &str, to: &str, sides: [&str; 2], angle: i32| {
            let [a, b] = sides;
            format!(
                r##"{{"from":{from},"to":{to},"rotation":{{"origin":[8,8,8],"axis":"y","angle":{angle}}},"faces":{{"{a}":{{"texture":"#all"}},"{b}":{{"texture":"#all"}}}}}}"##
            )
        };
        let model = |angle| {
            let along_x = plane("[1,0,8]", "[15,16,8]", ["north", "south"], angle);
            let along_z = plane("[8,0,1]", "[8,16,15]", ["west", "east"], angle);
            format!(r##"{{"textures":{{"all":"block/poppy"}},"elements":[{along_x},{along_z}]}}"##)
        };
        let png = crate::encode_png(&Image {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        })
        .unwrap();
        let normals = |angle| {
            let model = model(angle);
            let mut read = |path: &str| {
                Some(match path {
                    "assets/minecraft/textures/block/poppy.png" => png.clone(),
                    "assets/minecraft/blockstates/poppy.json" => {
                        br#"{"variants":{"":{"model":"block/poppy"}}}"#.to_vec()
                    }
                    "assets/minecraft/models/block/poppy.json" => model.clone().into_bytes(),
                    _ => return None,
                })
            };
            let sprite = bake_state_v774(&mut read, "poppy", &[], 0, ICON).unwrap();
            let quads = sprite.model.quads.iter();
            quads
                .map(|quad| (quad.normal, cross_of(&quad.corners)))
                .collect::<Vec<_>>()
        };
        let crossed = normals(45);
        assert_eq!(crossed.len(), 4);
        for (lit, real) in crossed {
            // Each side keeps the half of the world it looks into.
            assert_eq!(lit, [0.0, 0.0, real[2].signum()], "{real:?}");
        }
        // A plane that is turned less is lit from the side it is nearest to.
        let turned = normals(22);
        let sideways = turned.iter().filter(|(lit, _)| lit[0] != 0.0).count();
        assert_eq!(sideways, 2, "{turned:?}");
    }

    /// The way a held face looks: its corners go round against it.
    fn cross_of(corners: &[[f32; 3]; 4]) -> [f32; 3] {
        cross(sub(corners[2], corners[0]), sub(corners[1], corners[0]))
    }

    /// `1.21.11-shots-carried/state_tints` (oracle run 52306416297).
    #[test]
    fn a_sugar_cane_has_no_tint_and_a_lily_pad_that_of_its_item() {
        assert_eq!(default_block_tint("sugar_cane", &[]), None);
        assert_eq!(
            default_block_tint("lily_pad", &[]),
            Some([0x71, 0xc3, 0x5c])
        );
    }

    #[test]
    fn redstone_dust_is_tinted_by_its_power_and_stems_by_their_age() {
        let off = default_block_tint("redstone_wire", &[("power", "0")]);
        let full = default_block_tint("redstone_wire", &[("power", "15")]);
        assert_eq!(off, Some([76, 0, 0]));
        assert_eq!(full, Some([255, 50, 0]));
        let stem = default_block_tint("melon_stem", &[("age", "3")]);
        assert_eq!(stem, Some([96, 231, 12]));
        assert_eq!(default_block_tint("melon_stem", &[]), Some([0, 255, 0]));
        assert_eq!(default_block_tint("stone", &[]), None);
    }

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
        extrude_icon(&rgba, 32, [4.0, 8.0, 16.0], 2, &mut quads);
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
        extrude_icon(
            &sprite(&[(1, 1), (2, 1)]),
            32,
            [4.0, 8.0, 16.0],
            0,
            &mut quads,
        );
        assert_eq!(quads.len(), 2 + 6);
        let mut empty = Vec::new();
        extrude_icon(&sprite(&[]), 32, [4.0, 8.0, 16.0], 0, &mut empty);
        assert_eq!(empty.len(), 2);
        let mut outside = Vec::new();
        extrude_icon(&[], 32, [4.0, 8.0, 16.0], 0, &mut outside);
        assert_eq!(outside.len(), 2);
    }

    #[test]
    fn pixels_on_the_icon_border_get_edges_facing_out() {
        let mut quads = Vec::new();
        extrude_icon(&sprite(&[(0, 0)]), 32, [4.0, 8.0, 16.0], 0, &mut quads);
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

    fn cube_textures() -> (HashMap<String, String>, HashMap<String, [f32; 3]>) {
        let mut textures = HashMap::new();
        textures.insert("all".to_string(), "blocks/stone".to_string());
        let mut icons = HashMap::new();
        icons.insert("blocks/stone".to_string(), [100.0, 200.0, 16.0]);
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
        assert!((1.2..1.4).contains(&top.shade), "{}", top.shade);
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

    fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(rgba)
            .unwrap();
        out
    }

    fn files(entries: &[(&str, &str)]) -> HashMap<String, Vec<u8>> {
        let mut map: HashMap<String, Vec<u8>> = entries
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.as_bytes().to_vec()))
            .collect();
        map.insert(
            "assets/minecraft/textures/item/stick.png".into(),
            png(16, 16, &[255; 16 * 16 * 4]),
        );
        map.insert(
            "assets/minecraft/textures/block/stone.png".into(),
            png(16, 16, &[128; 16 * 16 * 4]),
        );
        map
    }

    fn bake(map: &HashMap<String, Vec<u8>>, item: &str) -> Option<HeldSprite> {
        bake_held_v774(&mut |path| map.get(path).cloned(), item, ICON)
    }

    #[test]
    fn definitions_resolve_plain_fallback_and_first_case_models() {
        let parse = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        let plain = parse(r#"{"model":{"type":"minecraft:model","model":"minecraft:item/stick"}}"#);
        assert_eq!(
            definition_model(&plain, 0).map(|found| found.1),
            Some("minecraft:item/stick")
        );
        let select = parse(
            r#"{"model":{"type":"minecraft:select","cases":[{"when":"a","model":{"type":"minecraft:model","model":"item/a"}}],"fallback":{"type":"minecraft:model","model":"item/b"}}}"#,
        );
        assert_eq!(
            definition_model(&select, 0).map(|found| found.1),
            Some("item/b")
        );
        let cases = parse(
            r#"{"model":{"type":"minecraft:select","cases":[{"when":"a","model":{"type":"minecraft:model","model":"item/a"}}]}}"#,
        );
        assert_eq!(
            definition_model(&cases, 0).map(|found| found.1),
            Some("item/a")
        );
        let special = parse(r#"{"model":{"type":"minecraft:special","base":"item/chest"}}"#);
        assert_eq!(definition_model(&special, 0).map(|found| found.1), None);
    }

    #[test]
    fn a_dropped_or_carried_maps_markings_take_the_map_colour() {
        let mut map = files(&[
            (
                "assets/minecraft/items/filled_map.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:item/filled_map","tints":[{"type":"minecraft:constant","value":-1},{"type":"minecraft:map_color","default":4603950}]}}"#,
            ),
            (
                "assets/minecraft/models/item/filled_map.json",
                r#"{"parent":"builtin/generated","textures":{"layer0":"item/filled_map","layer1":"item/filled_map_markings"}}"#,
            ),
        ]);
        let white = png(16, 16, &[255; 16 * 16 * 4]);
        for name in ["filled_map", "filled_map_markings"] {
            map.insert(
                format!("assets/minecraft/textures/item/{name}.png"),
                white.clone(),
            );
        }
        let sprite = bake(&map, "filled_map").expect("a map bakes");
        let pixel = |cell: u32| {
            let at = ((sprite.atlas.width + cell * CELL + 1) * 4) as usize;
            sprite.atlas.rgba[at..at + 4].to_vec()
        };
        assert_eq!(pixel(0), [255; 4]);
        assert_eq!(pixel(1), [0x46, 0x40, 0x2e, 255]);
    }

    #[test]
    fn a_potion_leaves_its_colour_to_the_stack_and_a_block_only_tints_the_faces_that_ask_for_it() {
        let mut map = files(&[
            (
                "assets/minecraft/items/potion.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:item/potion","tints":[{"type":"minecraft:potion","default":-13083194}]}}"#,
            ),
            (
                "assets/minecraft/models/item/potion.json",
                r#"{"parent":"builtin/generated","textures":{"layer0":"item/overlay","layer1":"item/bottle"}}"#,
            ),
            (
                "assets/minecraft/items/turf.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:block/turf","tints":[{"type":"minecraft:grass","downfall":1.0,"temperature":0.5}]}}"#,
            ),
            (
                "assets/minecraft/models/block/turf.json",
                r##"{"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"#top","tintindex":0},"down":{"texture":"#dirt"}}}],"textures":{"top":"block/top","dirt":"block/dirt"}}"##,
            ),
        ]);
        let white = png(16, 16, &[255; 16 * 16 * 4]);
        for name in ["item/overlay", "item/bottle", "block/top", "block/dirt"] {
            map.insert(
                format!("assets/minecraft/textures/{name}.png"),
                white.clone(),
            );
        }
        let mut climate = vec![0; 256 * 256 * 4];
        climate[(127 * 256 + 127) * 4..][..4].copy_from_slice(&[10, 200, 30, 255]);
        map.insert(
            "assets/minecraft/textures/colormap/grass.png".into(),
            png(256, 256, &climate),
        );
        let colour = |sprite: &HeldSprite, quad: usize| {
            let uv = sprite.model.quads[quad].uv[0];
            let (x, y) = (uv[0] as u32 / CELL, uv[1] as u32 / CELL);
            let at = (((y * CELL + 1) * sprite.atlas.width + x * CELL + 1) * 4) as usize;
            sprite.atlas.rgba[at..at + 3].to_vec()
        };
        let plain = bake(&map, "potion").expect("a potion bakes");
        assert_eq!(colour(&plain, 0), [255; 3], "the picture stays as it is");
        assert_eq!(plain.model.quads[0].tint, TINT_STACK);
        assert_eq!(plain.stack_colour, 0x38_5dc6);
        let last = plain.model.quads.len() - 1;
        assert_eq!(plain.model.quads[last].tint, TINT_NONE, "the glass");
        let turf = bake(&map, "turf").expect("a block bakes");
        let tinted: Vec<_> = (0..2).map(|quad| colour(&turf, quad)).collect();
        assert!(tinted.contains(&vec![10, 200, 30]) && tinted.contains(&vec![255; 3]));
    }

    #[test]
    fn a_skull_item_has_no_quads_but_its_kind_and_displays() {
        let map = files(&[
            (
                "assets/minecraft/items/dragon_head.json",
                r#"{"model":{"type":"minecraft:special","base":"minecraft:item/dragon_head","model":{"type":"minecraft:head","kind":"dragon"}}}"#,
            ),
            (
                "assets/minecraft/items/player_head.json",
                r#"{"model":{"type":"minecraft:special","base":"minecraft:item/template_skull","model":{"type":"minecraft:player_head"}}}"#,
            ),
            (
                "assets/minecraft/models/item/dragon_head.json",
                r#"{"parent":"item/template_skull","display":{"gui":{"translation":[-2,2,0],"rotation":[30,45,0],"scale":[0.6,0.6,0.6]}}}"#,
            ),
            (
                "assets/minecraft/models/item/template_skull.json",
                r#"{"display":{"gui":{"rotation":[30,45,0],"translation":[0,3,0],"scale":[1,1,1]},"ground":{"rotation":[0,0,0],"translation":[0,3,0],"scale":[0.5,0.5,0.5]},"fixed":{"rotation":[0,180,0],"translation":[0,4,0],"scale":[1,1,1]},"thirdperson_righthand":{"rotation":[45,45,0],"translation":[0,3,0],"scale":[0.5,0.5,0.5]}}}"#,
            ),
        ]);
        let player = bake(&map, "minecraft:player_head").expect("a player head bakes");
        assert!(player.model.quads.is_empty());
        let special = player.special.expect("special");
        assert_eq!(special.kind, "player_head");
        assert_eq!(special.ground.scale, [0.5; 3]);
        assert!((special.ground.translation[1] - 3.0 / 16.0).abs() < 1e-6);
        assert_eq!(special.fixed.rotation, [0.0, 180.0, 0.0]);
        assert_eq!(player.model.third_person.rotation, [45.0, 45.0, 0.0]);
        // The dragon head's own model replaces the gui display and keeps the rest.
        let dragon = bake(&map, "dragon_head").unwrap().special.unwrap();
        assert_eq!(dragon.kind, "head:dragon");
        assert_eq!(dragon.gui.scale, [0.6; 3]);
        assert_eq!(dragon.ground.scale, [0.5; 3]);
    }

    #[test]
    fn a_generated_item_extrudes_its_texture() {
        let map = files(&[
            (
                "assets/minecraft/items/stick.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:item/stick"}}"#,
            ),
            (
                "assets/minecraft/models/item/stick.json",
                r##"{"parent":"minecraft:item/generated","textures":{"layer0":"minecraft:item/stick"}}"##,
            ),
            (
                "assets/minecraft/models/item/generated.json",
                r#"{"parent":"builtin/generated","display":{"firstperson_righthand":{"rotation":[0,-90,25],"translation":[1.13,3.2,1.13],"scale":[0.68,0.68,0.68]}}}"#,
            ),
        ]);
        let sprite = bake(&map, "minecraft:stick").expect("stick");
        assert!(!sprite.model.block);
        assert_eq!(sprite.model.quads.len(), 2 + 4 * 16);
        assert_eq!(sprite.model.first_person.rotation, [0.0, -90.0, 25.0]);
        assert_eq!(sprite.model.first_person.scale, [0.68; 3]);
        assert_eq!(sprite.atlas.width, HELD_ATLAS);
        assert_eq!(
            sprite.atlas.rgba.len(),
            (HELD_ATLAS * HELD_ATLAS * 4) as usize
        );
    }

    #[test]
    fn a_block_item_bakes_every_face_of_its_elements() {
        let map = files(&[
            (
                "assets/minecraft/items/stone.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:block/stone"}}"#,
            ),
            (
                "assets/minecraft/models/block/stone.json",
                r##"{"parent":"minecraft:block/cube_all","textures":{"all":"minecraft:block/stone"}}"##,
            ),
            (
                "assets/minecraft/models/block/cube_all.json",
                r##"{"parent":"minecraft:block/cube","textures":{"particle":"#all","down":"#all","up":"#all","north":"#all","east":"#all","south":"#all","west":"#all"}}"##,
            ),
            (
                "assets/minecraft/models/block/cube.json",
                r##"{"parent":"minecraft:block/block","elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"down":{"texture":"#down"},"up":{"texture":"#up"},"north":{"texture":"#north"},"south":{"texture":"#south"},"west":{"texture":"#west"},"east":{"texture":"#east"}}}]}"##,
            ),
            (
                "assets/minecraft/models/block/block.json",
                r#"{"display":{"firstperson_righthand":{"rotation":[0,45,0],"scale":[0.4,0.4,0.4]}}}"#,
            ),
        ]);
        let sprite = bake(&map, "stone").expect("stone");
        assert!(sprite.model.block);
        assert_eq!(sprite.model.quads.len(), 6);
        assert_eq!(sprite.model.first_person.scale, [0.4; 3]);
    }

    #[test]
    fn special_unknown_and_unsafe_items_have_no_model() {
        let map = files(&[
            (
                "assets/minecraft/items/chest.json",
                r#"{"model":{"type":"minecraft:special","base":"minecraft:item/chest"}}"#,
            ),
            (
                "assets/minecraft/items/shield.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:item/shield"}}"#,
            ),
            (
                "assets/minecraft/models/item/shield.json",
                r#"{"parent":"builtin/entity"}"#,
            ),
        ]);
        assert_eq!(bake(&map, "chest"), None);
        assert_eq!(bake(&map, "shield"), None);
        assert_eq!(bake(&map, "missing"), None);
        assert_eq!(bake(&map, "../chest"), None);
        assert_eq!(bake(&map, ""), None);
    }

    /// A pack's finer icons keep as many texels as all of them have room for, items before others.
    #[test]
    fn item_icons_of_a_fine_pack_keep_their_size_while_all_fit() {
        let height = GUI_ICONS_EXTRA_TOP + GUI_ICONS_EXTRA_HEIGHT;
        let mut rgba = vec![0; (1024 * height * 4) as usize];
        for (side, items, others) in [
            (16, 16.0, 16.0),
            (64, 64.0, 32.0),
            (256, 64.0, 32.0),
            (1024, 64.0, 32.0),
        ] {
            let shown = side.min(MAX_ICON_SIZE);
            let image = Image {
                width: shown,
                height: shown,
                rgba: vec![255; (shown * shown * 4) as usize],
            };
            let names = (0..300)
                .map(|n| format!("items/item{n}"))
                .chain((0..350).map(|n| format!("blocks/block{n}")));
            let pictures: Vec<_> = names.map(|name| (name, Cow::Borrowed(&image))).collect();
            let icons = pack_icons(&mut rgba, 1024, 768, &pictures);
            assert_eq!(icons.len(), 650);
            assert_eq!(icons["items/item299"][2], items, "{side}");
            assert_eq!(icons["blocks/block0"][2], others, "{side}");
        }
    }

    #[test]
    fn icons_spill_into_extra_band_when_the_grid_is_full() {
        let width = 1024;
        let height = GUI_ICONS_EXTRA_TOP + GUI_ICONS_EXTRA_HEIGHT;
        let mut atlas = vec![0u8; (width * height * 4) as usize];
        let mut packer = IconPacker::new(width, width - CELL);
        let small = Image {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        };

        for _ in 0..width / CELL {
            packer.place(&mut atlas, &small).unwrap();
        }
        let spilled = packer.place(&mut atlas, &small).unwrap();

        assert_eq!(spilled, [1.0, (GUI_ICONS_EXTRA_TOP + 1) as f32, 16.0]);
    }

    #[test]
    fn high_res_icons_pack_into_extra_band_without_downscaling() {
        let width = 1024;
        let height = GUI_ICONS_EXTRA_TOP + GUI_ICONS_EXTRA_HEIGHT;
        let mut atlas = vec![0u8; (width * height * 4) as usize];
        let mut packer = IconPacker::new(width, 768);

        let small = Image {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        };
        let large = Image {
            width: 32,
            height: 32,
            rgba: vec![255; 32 * 32 * 4],
        };

        let p_small = packer.place(&mut atlas, &small).unwrap();
        let p_large = packer.place(&mut atlas, &large).unwrap();

        assert_eq!(p_small, [1.0, 769.0, 16.0]);
        assert_eq!(p_large, [1.0, (GUI_ICONS_EXTRA_TOP + 1) as f32, 32.0]);
    }
}
