#![cfg_attr(test, allow(clippy::unwrap_used))]

mod animation;
mod atlas;
mod block_models;
mod block_tints;
mod font_glyphs;
mod install;
mod item_definitions;
mod items;
mod jar_file;
mod lang;
mod mips;
mod mobs;
mod pack;
mod pack_blocks;
mod pack_name;
mod skin;
mod store;
mod tile_items;
mod tiles;
mod trim_textures;
mod unicode_font;
mod unicode_pages;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use jar_file::JarFile;

pub use animation::{Animator, TileAnimation, TileUpdate};
pub use atlas::{MAX_ATLAS_PAGES, MAX_ATLAS_SIZE, atlas_pages, pack_atlas, set_atlas_pages};
pub use block_models::{
    BakedModel, BakedQuad, Blockstate, Dir, ModelJsonCache, MultipartCase, Variant, When, bake,
    bake_cached, bake_variants, bake_variants_cached, blockstate_path, turn_element_point,
};
pub use font_glyphs::{
    Glyph, SHEET_CELL, SHEET_HIGH, SHEET_LEAD, SPACE_WIDTH, bold_offset, glyph_advance, glyph_for,
    glyph_widths, sheet_code,
};
pub use install::{ASSET_INDEX, GAME_VERSION, GRAPHICS_FAILED_EXIT_CODE, MISSING_FILES_EXIT_CODE};
pub use item_definitions::{
    Facts, InUse, ItemDefinitions, Look, MISSING_MODEL, MODEL_LOOK, Place, full_id,
    is_model_texture, look_parts, missing_texture,
};
pub use trim_textures::{dyed_case, paint_trim, read_with_trims, trimmed_case};

pub use block_tints::state_tint;
pub use items::{
    ContextDisplays, Displays, FINEST, GuiQuad, HELD_ATLAS, HeldModel, HeldQuad, HeldSprite,
    HeldTexture, ICON, ItemDisplay, ItemModel, ItemModels, Layer, MorePart, SpecialItem, TINT_NONE,
    TINT_STACK, fitted, frame_key,
};
pub use lang::{LanguageInfo, languages, read_language, read_language_json};
pub use mips::{MIP_LEVELS, MipRule, MipStrategy, finish_texture};
pub use mobs::{
    GLINT_SIZE, MOB_AREA_HEIGHT, MOB_AREA_WIDTH, MOB_ORIGINS, MOB_TEXTURE_COUNT, MOB_TEXTURES,
    MobTexture, MobTextureSpec,
};
pub use pack::{MAX_PACK_BYTES, ResourcePack};
pub use pack_name::pack_file_name;
pub use skin::{
    CAPE_HEIGHT, CAPE_WIDTH, LEGACY_SKIN_HEIGHT, MAX_TEXTURE_BYTES, convert_skin, player_cape,
    player_skin, player_skin_189,
};
pub use store::AssetStore;
pub use tile_items::{BANNER_TEXTURE_AT, SIGN_TEXTURE_AT, SKULL_TEXTURE_AT};
pub use tiles::{
    BANNER_PATTERNS, SheetRect, TILE_BANNER_SLOTS, TILE_GLYPH_SLOTS, TILE_SHEET_HEIGHT,
    TILE_SHEET_WIDTH, TileSheet, font_widths, pack_sheet, tile_banner_rect, tile_glyph_rect,
};
pub use unicode_font::{
    GLYPH_CELL, GLYPH_CELL_BYTES, GLYPH_COUNT, GLYPH_SIZES_PATH, GlyphSizes, glyph_cell,
    glyph_location, glyph_page_path, page_alpha,
};
pub use unicode_pages::UnicodeFont;

const PARTICLE_TEXTURE: &str = "assets/minecraft/textures/particle/particles.png";
const FOOTPRINT_TEXTURE: &str = "assets/minecraft/textures/particle/footprint.png";
pub const MAX_IMAGE_SIZE: u32 = 4096;
/// The widest and highest picture a pack may have: a sheet of 256 at 1024 texels a block, and a
/// strip of 64 frames of flowing water at that size.
pub const MAX_SOURCE_WIDTH: u32 = 16_384;
pub const MAX_SOURCE_HEIGHT: u32 = 131_072;
const MAX_SOURCE_PIXELS: u64 = 1 << 28;
const MAX_KEPT_PIXELS: u64 = 1 << 25;
const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_VERSION_META_BYTES: u64 = 4 * 1024 * 1024;
/// Entity texture folders whose files join the 1.21.11 block atlas.
const ENTITY_TILE_DIRS: [&str; 10] = [
    "entity/chest/",
    "entity/bed/",
    "entity/shulker/",
    "entity/signs/",
    "entity/signs/hanging/",
    "entity/skeleton/",
    "entity/zombie/",
    "entity/creeper/",
    "entity/piglin/",
    "entity/player/wide/",
];

/// An entity texture twice as wide as it is tall (signs, skulls) gets transparent rows added
/// below so it packs as a square tile; its pixels keep their place.
fn square_entity_tile(image: Image) -> Image {
    if image.width <= image.height
        || image.width as usize * image.height as usize * 4 != image.rgba.len()
    {
        return image;
    }
    let mut rgba = image.rgba;
    rgba.resize(image.width as usize * image.width as usize * 4, 0);
    Image {
        width: image.width,
        height: image.width,
        rgba,
    }
}

const BLOCK_TEXTURE_DIRS: [&str; 2] = [
    "assets/minecraft/textures/blocks/",
    "assets/minecraft/textures/block/",
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Minecraft directory not found; set MAKO_MINECRAFT_DIR")]
    MinecraftDirNotFound,
    #[error("Minecraft version {0} is not installed")]
    VersionNotInstalled(String),
    #[error("asset not found: {0}")]
    MissingFile(String),
    #[error("invalid resource pack: {0}")]
    InvalidResourcePack(&'static str),
    #[error("glyph_sizes.bin has {0} bytes, expected 65536")]
    InvalidGlyphSizes(usize),
    #[error("asset {0} is too large")]
    AssetTooLarge(String),
    #[error("pack.mcmeta: {0}")]
    PackMetadata(#[from] serde_json::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("png: {0}")]
    Png(#[from] png::DecodingError),
    #[error("png encoding: {0}")]
    PngEncode(#[from] png::EncodingError),
    #[error("unsupported image: {0}")]
    UnsupportedImage(String),
    #[error("invalid metadata: {0}")]
    InvalidMetadata(String),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvRect {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
}

#[derive(Debug, Clone)]
pub struct BlockAtlas {
    pub image: Image,
    pub tiles: HashMap<String, UvRect>,
    /// The smaller copies of a 1.21.11 atlas, largest first. `None` for 1.8.9, where the renderer
    /// makes them.
    pub mips: Option<Vec<Image>>,
    pub gutter: u32,
    /// The finest size a texture came in and the size it has here, if a pack had to be made
    /// smaller to fit.
    pub shrunk: Option<[u32; 2]>,
}

#[derive(Debug, Clone)]
pub struct MinecraftDir {
    root: PathBuf,
}

pub struct DecodedBlocks {
    pub(crate) dir: &'static str,
    pub(crate) tiles: Vec<(String, Image)>,
    /// The finest size of the textures and the size they were cut to, if they did not fit.
    cut: Option<[u32; 2]>,
}

/// A block texture as it is held: a strip no finer than its frames allow together.
fn fit_block(image: Image) -> Image {
    let (width, height) = (image.width, image.height);
    if width == 0 || height <= width || !height.is_multiple_of(width) {
        return image;
    }
    let frames = u64::from(height / width);
    let mut side = width.next_power_of_two();
    while side > atlas::SMALLEST_CUT
        && u64::from(side).pow(2) * 4 * frames > animation::MAX_ANIMATED_BYTES as u64
    {
        side /= 2;
    }
    atlas::cut_to(image, side)
}

/// What the atlas and the frames of the animations take of a block texture.
fn texture_bytes(image: &Image) -> [usize; 2] {
    let first = image
        .rgba
        .len()
        .min(image.width as usize * image.width as usize * 4);
    [first, image.rgba.len() - first]
}

/// A version's jar with the resource packs on top. Clones share the open file, so each thread can
/// read through its own.
#[derive(Clone)]
pub struct VersionJar {
    archive: zip::ZipArchive<JarFile>,
    packs: Vec<ResourcePack>,
}

impl MinecraftDir {
    pub fn default_root() -> Option<PathBuf> {
        Self::default_root_with(|key| std::env::var_os(key))
    }

    fn default_root_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
        match env("MAKO_MINECRAFT_DIR").filter(|v| !v.is_empty()) {
            Some(dir) => Some(PathBuf::from(dir)),
            None => default_dir(&env),
        }
    }

    pub fn locate() -> Result<Self> {
        Self::locate_with(|key| std::env::var_os(key))
    }

    fn locate_with(env: impl Fn(&str) -> Option<OsString>) -> Result<Self> {
        let root = Self::default_root_with(env).ok_or(Error::MinecraftDirNotFound)?;
        if root.is_dir() {
            Ok(Self { root })
        } else {
            Err(Error::MinecraftDirNotFound)
        }
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn version_jar_path(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(Error::VersionNotInstalled(id.to_string()));
        }
        Ok(self
            .root
            .join("versions")
            .join(id)
            .join(format!("{id}.jar")))
    }

    pub fn version_json_path(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(Error::VersionNotInstalled(id.to_string()));
        }
        Ok(self
            .root
            .join("versions")
            .join(id)
            .join(format!("{id}.json")))
    }

    pub fn has_version(&self, id: &str) -> bool {
        self.version_jar_path(id).is_ok_and(|path| path.is_file())
    }

    pub fn asset_index_for_version(&self, id: &str) -> Result<String> {
        let path = self.version_json_path(id)?;
        if !path.is_file() {
            return Err(Error::VersionNotInstalled(id.to_string()));
        }
        let file = std::fs::File::open(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_VERSION_META_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_VERSION_META_BYTES {
            return Err(Error::AssetTooLarge(format!("{id}.json")));
        }

        #[derive(serde::Deserialize)]
        struct VersionIndexRef {
            #[serde(rename = "assetIndex")]
            asset_index: Option<AssetIndexId>,
            assets: Option<String>,
        }

        #[derive(serde::Deserialize)]
        struct AssetIndexId {
            id: String,
        }

        let raw: VersionIndexRef = serde_json::from_slice(&bytes)
            .map_err(|e| Error::InvalidMetadata(format!("{id}.json: {e}")))?;
        raw.asset_index
            .map(|a| a.id)
            .or(raw.assets)
            .filter(|idx| valid_id(idx))
            .ok_or_else(|| Error::InvalidMetadata(format!("{id}.json missing valid asset index")))
    }

    pub fn blocks_report_path(&self, id: &str) -> Option<PathBuf> {
        self.report_path(id, "blocks.json")
    }

    pub fn items_report_path(&self, id: &str) -> Option<PathBuf> {
        self.report_path(id, "items.json")
    }

    fn report_path(&self, id: &str, name: &str) -> Option<PathBuf> {
        if !valid_id(id) {
            return None;
        }
        let versioned = self
            .root
            .join("versions")
            .join(id)
            .join(format!("reports/{name}"));
        if versioned.is_file() {
            return Some(versioned);
        }
        let shared = self.root.join(format!("reports/{name}"));
        shared.is_file().then_some(shared)
    }

    pub fn registries_report_path(&self, id: &str) -> Option<PathBuf> {
        if !valid_id(id) {
            return None;
        }
        let versioned = self
            .root
            .join("versions")
            .join(id)
            .join("reports/registries.json");
        if versioned.is_file() {
            return Some(versioned);
        }
        let shared = self.root.join("reports/registries.json");
        shared.is_file().then_some(shared)
    }

    pub fn version(&self, id: &str) -> Result<VersionJar> {
        let path = self.version_jar_path(id)?;
        if !path.is_file() {
            return Err(Error::VersionNotInstalled(id.to_string()));
        }
        let archive = zip::ZipArchive::new(JarFile::new(std::fs::File::open(path)?)?)?;
        Ok(VersionJar {
            archive,
            packs: Vec::new(),
        })
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id != ".." && id != "." && !id.contains(['/', '\\', '\0'])
}

fn default_dir(env: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if cfg!(windows) {
        env("APPDATA").map(|p| PathBuf::from(p).join(".minecraft"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|p| {
            PathBuf::from(p)
                .join("Library")
                .join("Application Support")
                .join("minecraft")
        })
    } else {
        env("HOME").map(|p| PathBuf::from(p).join(".minecraft"))
    }
}

impl VersionJar {
    /// Leaves the jar as the game ships it until [`Self::put_packs`].
    pub fn take_packs(&mut self) -> Vec<ResourcePack> {
        std::mem::take(&mut self.packs)
    }

    pub fn put_packs(&mut self, packs: Vec<ResourcePack>) {
        self.packs = packs;
    }

    pub fn with_packs(mut self, packs: Vec<ResourcePack>) -> Self {
        self.packs = packs;
        self
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        for pack in self.packs.iter().rev().filter(|pack| pack.contains(path)) {
            match pack.read(path) {
                Err(Error::MissingFile(_)) => {}
                layer => return layer,
            }
        }
        self.read_base(path)
    }

    pub fn read_layers(&mut self, path: &str) -> Result<Vec<Vec<u8>>> {
        let mut layers = Vec::new();
        pack::append_layer(&mut layers, self.read_base(path))?;
        for pack in self.packs.iter().filter(|pack| pack.contains(path)) {
            pack::append_layer(&mut layers, pack.read(path))?;
        }
        Ok(layers)
    }

    /// The picture at `path` from the topmost pack whose copy can be used, or the game's own. A
    /// copy that cannot be read, or that `fit` turns down, is skipped with a warning: one odd file
    /// must not cost the player the whole pack.
    pub(crate) fn usable_image(
        &mut self,
        path: &str,
        fit: impl Fn(Image) -> Option<Image>,
    ) -> Result<Image> {
        self.usable_decoded(path, decode_png, fit)
    }

    fn usable_decoded(
        &mut self,
        path: &str,
        decode: fn(&[u8]) -> Result<Image>,
        fit: impl Fn(Image) -> Option<Image>,
    ) -> Result<Image> {
        let usable = |bytes: Result<Vec<u8>>| {
            fit(decode(&bytes?)?).ok_or_else(|| Error::UnsupportedImage(path.to_string()))
        };
        for pack in self.packs.iter().rev().filter(|pack| pack.contains(path)) {
            match usable(pack.read(path)) {
                Ok(image) => return Ok(image),
                Err(error) => log::warn!("resource pack {}: skipping {path}: {error}", pack.name),
            }
        }
        usable(self.read_base(path))
    }

    /// The topmost picture at `path` that can be read, with its `.mcmeta` and the size the game's
    /// own has. A pack may have it in any size.
    pub fn read_picture(&mut self, path: &str) -> Result<PackPicture> {
        let own_size = self.read_base(path).ok().and_then(|bytes| png_size(&bytes));
        let meta_path = format!("{path}.mcmeta");
        let mut found = None;
        for pack in self.packs.iter().rev().filter(|pack| pack.contains(path)) {
            match pack.read(path).and_then(|bytes| decode_png(&bytes)) {
                Ok(image) => {
                    found = Some((image, pack.read(&meta_path).ok()));
                    break;
                }
                Err(error) => log::warn!("resource pack {}: skipping {path}: {error}", pack.name),
            }
        }
        let (image, meta) = match found {
            Some(found) => found,
            None => (
                decode_png(&self.read_base(path)?)?,
                self.read_base(&meta_path).ok(),
            ),
        };
        Ok(PackPicture {
            own_size: own_size.unwrap_or((image.width, image.height)),
            image,
            meta,
        })
    }

    /// Sorted entry names that start with `prefix` and end with `suffix`.
    pub fn names_with(&mut self, prefix: &str, suffix: &str) -> Vec<String> {
        self.names_matching(|name| name.starts_with(prefix) && name.ends_with(suffix))
    }

    /// The sorted names of the jar's and the packs' entries that `keep` accepts. They are listed
    /// anew each time, so that the jar holds no second copy of all its names.
    fn names_matching(&self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        let mut names: Vec<String> = self
            .archive
            .file_names()
            .filter_map(|name| name.ok())
            .filter(|name| keep(name))
            .map(|name| name.into_owned())
            .chain(
                self.packs
                    .iter()
                    .flat_map(ResourcePack::names)
                    .filter(|name| keep(name))
                    .map(str::to_owned),
            )
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The files at `paths`, in their order.
    pub fn read_all(&self, paths: &[String]) -> Vec<Result<Vec<u8>>> {
        self.read_with(paths, |jar, path| jar.read(path))
    }

    /// Runs `job` for every item on all cores, each with its own reader. The results keep the
    /// order of the items.
    fn read_with<T: Sync, R: Send>(
        &self,
        items: &[T],
        job: impl Fn(&mut Self, &T) -> R + Sync,
    ) -> Vec<R> {
        items
            .par_iter()
            .with_min_len(READS_PER_JOB)
            .map_init(|| self.clone(), |jar, item| job(jar, item))
            .collect()
    }

    fn read_base(&mut self, path: &str) -> Result<Vec<u8>> {
        // `by_name` decodes every name in the archive to look for one that is missing. That can only
        // find names that are not ASCII.
        let index = if path.is_ascii() {
            self.archive.index_for_name_raw(path.as_bytes())
        } else {
            self.archive.index_for_name(path)
        };
        let index = index.ok_or_else(|| Error::MissingFile(path.to_string()))?;
        let entry = self.archive.by_index(index)?;
        let size = entry.size();
        pack::read_entry(entry, size, MAX_ENTRY_BYTES, path)
    }

    pub fn decode_block_textures(&mut self) -> Result<DecodedBlocks> {
        let mut names = self.names_matching(|name| {
            BLOCK_TEXTURE_DIRS
                .iter()
                .any(|dir| texture_stem(name, dir).is_some())
        });
        let dir = BLOCK_TEXTURE_DIRS
            .iter()
            .copied()
            .find(|dir| names.iter().any(|n| texture_stem(n, dir).is_some()))
            .ok_or_else(|| Error::MissingFile(BLOCK_TEXTURE_DIRS[0].to_string()))?;
        names.retain(|name| texture_stem(name, dir).is_some());

        let pack_blocks = self.pack_blocks();
        let added: Vec<(String, &String)> = pack_blocks
            .textures
            .iter()
            .map(|stem| (format!("assets/minecraft/textures/{stem}.png"), stem))
            .filter(|(path, _)| self.packs.iter().any(|pack| pack.contains(path)))
            .collect();
        let textures: Vec<(&String, &str)> = names
            .iter()
            .filter_map(|name| Some((name, texture_stem(name, dir)?)))
            .chain(added.iter().map(|(path, stem)| (path, stem.as_str())))
            .collect();
        // The files of a pack can be huge: they are read one by one, when they are decoded.
        let packs = RefCell::new(self.clone());
        let packs = &packs;
        let files = textures.chunks(READ_BATCH).flat_map(|batch| {
            let own = self.read_with(batch, |jar, &(name, _)| {
                let in_pack = jar.packs.iter().any(|pack| pack.contains(name));
                (!in_pack).then(|| jar.read(name))
            });
            batch.iter().zip(own).map(move |(&(name, stem), bytes)| {
                let bytes = bytes.unwrap_or_else(|| packs.borrow_mut().read(name));
                (name.clone(), stem.to_string(), bytes)
            })
        });
        let finest = AtomicU32::new(0);
        let fit = |image: Image| {
            finest.fetch_max(image.width, Ordering::Relaxed);
            fit_block(image)
        };
        let budget = atlas_pages() as usize * (MAX_ATLAS_SIZE as usize).pow(2) * 4;
        let (mut tiles, broken, side) = decode_textures(files, budget, DECODE_BATCH_COST, fit)?;
        for (name, stem) in broken {
            match self.usable_decoded(&name, decode_strip_png, |image| Some(fit(image))) {
                Ok(image) => tiles.push((stem, image)),
                Err(error) => log::warn!("skipping texture {name}: {error}"),
            }
        }
        for (old, new) in &pack_blocks.renamed {
            let picture = tiles.iter().find(|(stem, _)| stem == new);
            if let Some(picture) = picture.map(|(_, image)| image.clone())
                && let Some(tile) = tiles.iter_mut().find(|(stem, _)| stem == old)
            {
                tile.1 = picture;
            }
        }
        Ok(DecodedBlocks {
            dir,
            tiles,
            cut: Some([finest.into_inner(), side]).filter(|&[finest, side]| side < finest),
        })
    }

    pub fn block_atlas_from(&self, decoded: &DecodedBlocks) -> Result<BlockAtlas> {
        let tiles = decoded
            .tiles
            .iter()
            .map(|(stem, image)| (stem.clone(), Cow::Borrowed(image)))
            .collect();
        let mut atlas = atlas::pack_tiles(tiles, MAX_ATLAS_SIZE, atlas_pages(), true, 0)?;
        note_cut(&mut atlas, decoded.cut);
        Ok(atlas)
    }

    pub fn block_atlas(&mut self) -> Result<BlockAtlas> {
        pack_atlas(self.decode_block_textures()?.tiles)
    }

    /// The block atlas with the chest and bed entity textures added as tiles
    /// named `entity/chest/normal`, `entity/bed/red` and so on: 1.21.11
    /// draws those blocks from entity models, which the client rebuilds as
    /// block quads.
    pub fn block_atlas_with_entities(&mut self) -> Result<BlockAtlas> {
        let decoded = self.decode_block_textures()?;
        let cut = decoded.cut;
        let mut tiles: Vec<(String, Image)> = decoded.tiles;
        let names = self.names_matching(|name| {
            name.starts_with("assets/minecraft/textures/entity/") && name.ends_with(".png")
        });
        let entities: Vec<(&String, String)> = names
            .iter()
            .filter_map(|name| {
                let tile = ENTITY_TILE_DIRS.iter().find_map(|dir| {
                    let stem = name
                        .strip_prefix("assets/minecraft/textures/")?
                        .strip_prefix(dir)?
                        .strip_suffix(".png")?;
                    (!stem.is_empty() && !stem.contains('/')).then(|| format!("{dir}{stem}"))
                })?;
                Some((name, tile))
            })
            .collect();
        let images = self.read_with(&entities, |jar, (name, _)| {
            jar.usable_image(name, Some).map(square_entity_tile)
        });
        for ((name, tile), image) in entities.into_iter().zip(images) {
            match image {
                Ok(image) => tiles.push((tile, image)),
                Err(e) => log::warn!("skipping texture {name}: {e}"),
            }
        }
        let rule_stem = |name: &str| {
            name.strip_prefix(decoded.dir)
                .and_then(|n| n.strip_suffix(".png.mcmeta"))
                .filter(|stem| !stem.is_empty() && !stem.contains('/'))
                .map(str::to_string)
        };
        let mut rules = HashMap::new();
        for name in self.names_matching(|name| rule_stem(name).is_some()) {
            if let (Some(stem), Ok(json)) = (rule_stem(&name), self.read(&name)) {
                rules.insert(stem, MipRule::from_mcmeta(&json));
            }
        }
        let mut atlas = atlas::pack_atlas_unscaled(tiles)?;
        mips::finish_atlas(&mut atlas, &rules);
        note_cut(&mut atlas, cut);
        Ok(atlas)
    }

    pub fn block_animations_from(
        &mut self,
        atlas: &BlockAtlas,
        decoded: Option<&DecodedBlocks>,
    ) -> Vec<TileAnimation> {
        let by_stem: FxHashMap<&str, &Image> = decoded
            .map(|d| d.tiles.iter().map(|(s, img)| (s.as_str(), img)).collect())
            .unwrap_or_default();
        let decoded_dir = decoded.map(|d| d.dir);
        let names: Vec<String> = self
            .archive
            .file_names()
            .filter_map(|n| n.ok())
            .filter(|n| n.ends_with(".png.mcmeta"))
            .map(|n| n.into_owned())
            .collect();
        let mut animations = Vec::new();
        let mut pending = Vec::new();
        let mut left = animation::MAX_ANIMATIONS_BYTES;
        for dir in BLOCK_TEXTURE_DIRS {
            for name in &names {
                let Some(stem) = name
                    .strip_prefix(dir)
                    .and_then(|n| n.strip_suffix(".png.mcmeta"))
                    .filter(|stem| !stem.is_empty() && !stem.contains('/'))
                else {
                    continue;
                };
                let Ok(meta) = self.read(name) else {
                    continue;
                };
                if decoded_dir == Some(dir)
                    && let Some(&strip) = by_stem.get(stem)
                {
                    if let Some(animation) = animation::build(atlas, stem, strip, &meta, &mut left)
                    {
                        animations.push(animation);
                    }
                    continue;
                }
                pending.push((format!("{dir}{stem}.png"), stem.to_string(), meta));
            }
        }
        let files = pending.into_iter().filter_map(|(path, stem, meta)| {
            let bytes = self.read(&path).ok()?;
            Some(((stem, meta), bytes))
        });
        decode_batched(files, decode_strip_png, |(stem, meta), strip| {
            if let Ok(strip) = strip
                && let Some(animation) = animation::build(atlas, &stem, &strip, &meta, &mut left)
            {
                animations.push(animation);
            }
        });
        animations.sort_by(|a, b| a.name.cmp(&b.name));
        animations
    }

    pub fn block_animations(&mut self, atlas: &BlockAtlas) -> Vec<TileAnimation> {
        self.block_animations_from(atlas, None)
    }
}

/// Says that `atlas` holds textures made smaller while they were decoded.
fn note_cut(atlas: &mut BlockAtlas, cut: Option<[u32; 2]>) {
    atlas.shrunk = match (cut, atlas.shrunk) {
        (Some([wanted, kept]), Some([other, least])) => Some([wanted.max(other), kept.min(least)]),
        (cut, packed) => cut.or(packed),
    };
}

pub const GUI_ATLAS_SIZE: u32 = 1024;
pub const GUI_WINDOWS_TOP: u32 = 1792;
pub const GUI_GLYPH_TOP: u32 = GUI_WINDOWS_TOP + 256;
pub const GUI_GLYPH_ROWS: u32 = 64;
pub const GUI_SKULL_TOP: u32 = GUI_GLYPH_TOP + GUI_GLYPH_ROWS * 16;
pub const GUI_ICONS_EXTRA_TOP: u32 = GUI_SKULL_TOP + 256;
pub const GUI_ICONS_EXTRA_HEIGHT: u32 = 1792;
pub const GUI_ATLAS_HEIGHT: u32 = GUI_ICONS_EXTRA_TOP + GUI_ICONS_EXTRA_HEIGHT;
pub const GUI_ICONS_TOP: u32 = 768;
pub const BANNER_CELL: u32 = 64;
pub const BANNER_SLOTS: usize = 60;

pub fn banner_slot_origin(slot: usize) -> Option<(u32, u32)> {
    let cell = BANNER_CELL;
    let first = (1024 - GUI_GALACTIC.size) / cell;
    let full = 1024 / cell;
    let (column, row) = match slot {
        s if s < 2 * first as usize => (
            GUI_GALACTIC.size / cell + (s as u32 % first),
            s as u32 / first,
        ),
        s if s < BANNER_SLOTS => {
            let rest = s as u32 - 2 * first;
            (rest % full, 2 + rest / full)
        }
        _ => return None,
    };
    Some((column * cell, GUI_GALACTIC.y + row * cell))
}
const GRASS_COLORMAP: &str = "assets/minecraft/textures/colormap/grass.png";
const FOLIAGE_COLORMAP: &str = "assets/minecraft/textures/colormap/foliage.png";

#[derive(Debug, Clone)]
pub struct GuiAtlas {
    pub image: Image,
    pub icons: HashMap<String, [f32; 3]>,
    pub grass: u32,
    pub foliage: u32,
    /// The sheets a pack draws finer than the atlas holds them, with their places in it.
    pub finer: FinerSheets,
}

pub type FinerSheets = Vec<([u32; 4], Image)>;

/// What the finer sheets of a pack may take together.
const FINER_SHEET_BYTES: usize = 256 * 1024 * 1024;

/// Halves the sheets until all of them fit [`FINER_SHEET_BYTES`], dropping those no finer than the
/// atlas then.
fn fit_finer_sheets(finer: &mut FinerSheets) {
    let mut side = MAX_IMAGE_SIZE;
    while finer
        .iter()
        .map(|(_, image)| image.rgba.len())
        .sum::<usize>()
        > FINER_SHEET_BYTES
    {
        side /= 2;
        for (_, image) in finer.iter_mut() {
            if image.width > side {
                *image = resample(image, side, side);
            }
        }
        finer.retain(|(place, image)| image.width > place[2]);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuiSheet {
    pub path: &'static str,
    pub x: u32,
    pub y: u32,
    pub size: u32,
}

pub const GUI_WIDGETS: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/widgets.png",
    x: 0,
    y: 0,
    size: 256,
};
pub const GUI_ICONS: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/icons.png",
    x: 256,
    y: 0,
    size: 256,
};
pub const GUI_FONT: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/font/ascii.png",
    x: 0,
    y: 256,
    size: 128,
};
pub const GUI_GALACTIC: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/font/ascii_sga.png",
    x: 0,
    y: 1536,
    size: 128,
};
pub const GUI_BACKGROUND: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/options_background.png",
    x: 128,
    y: 256,
    size: 16,
};
pub const GUI_INVENTORY: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/container/inventory.png",
    x: 512,
    y: 0,
    size: 256,
};
const fn container_sheet(path: &'static str, x: u32, y: u32) -> GuiSheet {
    GuiSheet {
        path,
        x,
        y,
        size: 256,
    }
}

pub const GUI_CHEST: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/generic_54.png",
    768,
    0,
);
pub const GUI_FURNACE: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/furnace.png",
    256,
    256,
);
pub const GUI_DISPENSER: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/dispenser.png",
    512,
    256,
);
pub const GUI_CRAFTING: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/crafting_table.png",
    768,
    256,
);
pub const GUI_ANVIL: GuiSheet =
    container_sheet("assets/minecraft/textures/gui/container/anvil.png", 0, 512);
pub const GUI_ENCHANTING: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/enchanting_table.png",
    256,
    512,
);
pub const GUI_BREWING: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/brewing_stand.png",
    512,
    512,
);
pub const GUI_HOPPER: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/hopper.png",
    768,
    512,
);
pub const GUI_ACHIEVEMENT_MAP: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/achievement/achievement_background.png",
    0,
    1024,
);
pub const GUI_STATS: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/container/stats_icons.png",
    x: 256,
    y: 1024,
    size: 128,
};

pub const GUI_BOOK: GuiSheet = container_sheet("assets/minecraft/textures/gui/book.png", 640, 1024);

pub const GUI_CREATIVE_ITEMS: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/creative_inventory/tab_items.png",
    0,
    1280,
);
pub const GUI_CREATIVE_SEARCH: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/creative_inventory/tab_item_search.png",
    256,
    1280,
);
pub const GUI_CREATIVE_INVENTORY: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/creative_inventory/tab_inventory.png",
    512,
    1280,
);
pub const GUI_CREATIVE_TABS: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/creative_inventory/tabs.png",
    768,
    1280,
);

pub const GUI_VILLAGER: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/villager.png",
    0,
    GUI_WINDOWS_TOP,
);
pub const GUI_BEACON: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/beacon.png",
    256,
    GUI_WINDOWS_TOP,
);

const BLOCK_TILE: u32 = 16;

const fn tile_sheet(path: &'static str, x: u32, y: u32) -> GuiSheet {
    GuiSheet {
        path,
        x,
        y,
        size: BLOCK_TILE,
    }
}

/// Block textures behind the Achievements map, in the free row next to the font sheet (the last one under the statistics icons).
pub const GUI_TILE_STONE: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/stone.png", 144, 256);
pub const GUI_TILE_DIRT: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/dirt.png", 160, 256);
pub const GUI_TILE_SAND: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/sand.png", 176, 256);
pub const GUI_TILE_BEDROCK: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/bedrock.png", 192, 256);
pub const GUI_TILE_IRON_ORE: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/iron_ore.png", 208, 256);
pub const GUI_TILE_COAL_ORE: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/coal_ore.png", 224, 256);
pub const GUI_TILE_DIAMOND_ORE: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/diamond_ore.png", 240, 256);
pub const GUI_TILE_REDSTONE_ORE: GuiSheet = tile_sheet(
    "assets/minecraft/textures/blocks/redstone_ore.png",
    256,
    1152,
);

pub const GUI_SHEETS: [GuiSheet; 31] = [
    GUI_TILE_STONE,
    GUI_TILE_DIRT,
    GUI_TILE_SAND,
    GUI_TILE_BEDROCK,
    GUI_TILE_IRON_ORE,
    GUI_TILE_COAL_ORE,
    GUI_TILE_DIAMOND_ORE,
    GUI_TILE_REDSTONE_ORE,
    GUI_WIDGETS,
    GUI_ICONS,
    GUI_FONT,
    GUI_BACKGROUND,
    GUI_INVENTORY,
    GUI_CHEST,
    GUI_FURNACE,
    GUI_DISPENSER,
    GUI_CRAFTING,
    GUI_ANVIL,
    GUI_ENCHANTING,
    GUI_BREWING,
    GUI_HOPPER,
    GUI_ACHIEVEMENT_MAP,
    GUI_STATS,
    GUI_BOOK,
    GUI_CREATIVE_ITEMS,
    GUI_CREATIVE_SEARCH,
    GUI_CREATIVE_INVENTORY,
    GUI_CREATIVE_TABS,
    GUI_GALACTIC,
    GUI_VILLAGER,
    GUI_BEACON,
];

fn colormap_center_of(image: &Image, fallback: u32) -> u32 {
    let (x, y) = (127 * image.width / 256, 127 * image.height / 256);
    let i = ((y * image.width + x) * 4) as usize;
    match image.rgba.get(i..i + 3) {
        Some(&[r, g, b]) => (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
        _ => fallback,
    }
}

fn colormap_center(jar: &mut VersionJar, path: &str, fallback: u32) -> u32 {
    let image = match jar.read(path).and_then(|bytes| decode_png(&bytes)) {
        Ok(image) => image,
        Err(e) => {
            log::warn!("cannot read {path}: {e}");
            return fallback;
        }
    };
    colormap_center_of(&image, fallback)
}

impl VersionJar {
    pub fn biome_colormaps(&mut self) -> Result<(Image, Image)> {
        let grass = self.usable_image(GRASS_COLORMAP, Some)?;
        let foliage = self.usable_image(FOLIAGE_COLORMAP, Some)?;
        Ok((grass, foliage))
    }

    pub fn gui_atlas(&mut self) -> Result<GuiAtlas> {
        self.gui_atlas_with(None, None, None)
    }

    pub fn gui_atlas_with(
        &mut self,
        decoded_blocks: Option<&DecodedBlocks>,
        grass_map: Option<&Image>,
        foliage_map: Option<&Image>,
    ) -> Result<GuiAtlas> {
        let (mut image, finer) = self.gui_sheets()?;
        let icons = items::place_icons_with_blocks(
            self,
            &mut image.rgba,
            GUI_ATLAS_SIZE,
            GUI_ICONS_TOP,
            decoded_blocks,
        )?;
        let grass = grass_map.map_or_else(
            || colormap_center(self, GRASS_COLORMAP, 0x79c05a),
            |img| colormap_center_of(img, 0x79c05a),
        );
        let foliage = foliage_map.map_or_else(
            || colormap_center(self, FOLIAGE_COLORMAP, 0x59ae30),
            |img| colormap_center_of(img, 0x59ae30),
        );
        Ok(GuiAtlas {
            image,
            icons,
            grass,
            foliage,
            finer,
        })
    }

    fn gui_sheets(&mut self) -> Result<(Image, FinerSheets)> {
        let size = GUI_ATLAS_SIZE as usize;
        let mut rgba = vec![0u8; size * GUI_ATLAS_HEIGHT as usize * 4];
        let mut raw = Vec::with_capacity(GUI_SHEETS.len());
        for sheet in GUI_SHEETS {
            raw.push((sheet, self.read(sheet.path)));
        }
        let decoded: Vec<_> = raw
            .into_par_iter()
            .map(|(sheet, bytes)| {
                let image = bytes.and_then(|bytes| decode_png(&bytes)).ok();
                (
                    sheet,
                    image.and_then(|image| sheet_pictures(image, sheet.size)),
                )
            })
            .collect();
        let mut finer = Vec::new();
        for (sheet, pictures) in decoded {
            let (image, fine) = match pictures {
                Some(pictures) => pictures,
                None => (
                    self.usable_image(sheet.path, |image| fit_sheet(image, sheet.size))?,
                    None,
                ),
            };
            if let Some(fine) = fine {
                finer.push(([sheet.x, sheet.y, sheet.size, sheet.size], fine));
            }
            let row_bytes = sheet.size as usize * 4;
            for y in 0..sheet.size as usize {
                let src = y * row_bytes;
                let dst = (((sheet.y as usize + y) * size) + sheet.x as usize) * 4;
                rgba[dst..dst + row_bytes].copy_from_slice(&image.rgba[src..src + row_bytes]);
            }
        }
        fit_finer_sheets(&mut finer);
        let image = Image {
            width: GUI_ATLAS_SIZE,
            height: GUI_ATLAS_HEIGHT,
            rgba,
        };
        Ok((image, finer))
    }
}

/// A sheet as the atlas holds it, and as the pack has it if that is finer.
fn sheet_pictures(image: Image, size: u32) -> Option<(Image, Option<Image>)> {
    let fine = (size != BLOCK_TILE && image.width == image.height && image.width > size)
        .then(|| image.clone());
    Some((fit_sheet(image, size)?, fine))
}

pub const STEVE_SKIN: &str = "assets/minecraft/textures/entity/steve.png";
pub const ALEX_SKIN: &str = "assets/minecraft/textures/entity/alex.png";
pub const SKIN_SIZE: u32 = 64;

/// `image` stretched to `width` x `height`, each pixel taken from the same place in the picture.
fn resample(image: &Image, width: u32, height: u32) -> Image {
    let at = |to: u32, from: u32, of: u32| (u64::from(to) * u64::from(from) / u64::from(of)) as u32;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let row = at(y, image.height, height) as usize * image.width as usize;
        for x in 0..width {
            let offset = (row + at(x, image.width, width) as usize) * 4;
            rgba.extend_from_slice(&image.rgba[offset..offset + 4]);
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

/// Packs come with GUI sheets of any size (128 for an 8x pack, 1024 for a 64x one) and with
/// animated block textures: a sheet is stretched, of a strip the first frame is used.
fn fit_sheet(image: Image, size: u32) -> Option<Image> {
    let image = if size == BLOCK_TILE {
        atlas::first_frame(image)?
    } else {
        image
    };
    if image.width == size && image.height == size {
        return Some(image);
    }
    Some(resample(&image, size, size))
}

fn fit_texture(image: Image, width: u32, height: u32) -> Option<Image> {
    if width == image.width && height == image.height {
        return Some(image);
    }
    let scale = image.width / width;
    if scale == 0 || image.width != width * scale || image.height != height * scale {
        return None;
    }
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let offset = ((y * image.width + x) * scale * 4) as usize;
            rgba.extend_from_slice(&image.rgba[offset..offset + 4]);
        }
    }
    Some(Image {
        width,
        height,
        rgba,
    })
}

impl VersionJar {
    pub fn default_skins(&mut self) -> Result<(Image, Image)> {
        let mut load =
            |path| self.usable_image(path, |image| fit_texture(image, SKIN_SIZE, SKIN_SIZE));
        Ok((load(STEVE_SKIN)?, load(ALEX_SKIN)?))
    }
}

pub const SUN_TEXTURE: &str = "assets/minecraft/textures/environment/sun.png";
pub const MOON_PHASES_TEXTURE: &str = "assets/minecraft/textures/environment/moon_phases.png";
pub const RAIN_TEXTURE: &str = "assets/minecraft/textures/environment/rain.png";
pub const SNOW_TEXTURE: &str = "assets/minecraft/textures/environment/snow.png";
pub const SHADOW_TEXTURE: &str = "assets/minecraft/textures/misc/shadow.png";

impl VersionJar {
    pub fn sky_textures(&mut self) -> Result<(Image, Image)> {
        let sun = self.usable_image(SUN_TEXTURE, Some)?;
        let moon = self.usable_image(MOON_PHASES_TEXTURE, Some)?;
        Ok((sun, moon))
    }

    pub fn weather_textures(&mut self) -> Result<(Image, Image)> {
        let rain = self.usable_image(RAIN_TEXTURE, Some)?;
        let snow = self.usable_image(SNOW_TEXTURE, Some)?;
        Ok((rain, snow))
    }

    pub fn particle_sheet(&mut self) -> Result<Image> {
        self.usable_image(PARTICLE_TEXTURE, Some)
    }

    pub fn footprint_texture(&mut self) -> Result<Image> {
        self.usable_image(FOOTPRINT_TEXTURE, Some)
    }

    /// Builds a 16 x 16 cell sheet from single particle textures
    /// (`textures/particle/<name>.png`), each scaled to its cell. A missing
    /// texture leaves its cell empty.
    pub fn particle_sprite_sheet(&mut self, cells: &[(usize, String)]) -> Image {
        self.particle_sprite_sheet_rows(cells, 16)
    }

    /// Like `particle_sprite_sheet` for a sheet `rows` cells tall (16 wide).
    pub fn particle_sprite_sheet_rows(&mut self, cells: &[(usize, String)], rows: usize) -> Image {
        let files = cells.iter().filter_map(|(cell, name)| {
            let (name, frame) = match name.split_once('#') {
                Some((name, frame)) => (name, frame.parse::<usize>().ok()),
                None => (name.as_str(), None),
            };
            let path = format!("assets/minecraft/textures/particle/{name}.png");
            Some(((*cell, frame), self.read(&path).ok()?))
        });
        let files: Vec<_> = files.collect();
        let side = particle_cell(files.iter().filter_map(|(_, bytes)| png_width(bytes)));
        let sheet_side = side * 16;
        let height_px = side * rows;
        let mut rgba = vec![0u8; sheet_side * height_px * 4];
        decode_batched(files.into_iter(), decode_png, |(cell, frame), image| {
            let Ok(image) = image else {
                return;
            };
            let (width, height) = (image.width as usize, image.height as usize);
            if cell >= 16 * rows || image.rgba.len() != width * height * 4 {
                return;
            }
            let (first, height) = frame.map_or((0, height), |frame| (frame * width, width));
            if width * (first + height) * 4 > image.rgba.len() {
                return;
            }
            let (left, top) = (cell % 16 * side, cell / 16 * side);
            for y in 0..side {
                for x in 0..side {
                    let from = ((first + y * height / side) * width + x * width / side) * 4;
                    let to = ((top + y) * sheet_side + left + x) * 4;
                    rgba[to..to + 4].copy_from_slice(&image.rgba[from..from + 4]);
                }
            }
        });
        Image {
            width: sheet_side as u32,
            height: height_px as u32,
            rgba,
        }
    }
}

/// The side of one cell of a particle sheet: the finest of its textures, within limits.
fn particle_cell(widths: impl Iterator<Item = u32>) -> usize {
    widths.max().unwrap_or(0).clamp(32, 256).next_power_of_two() as usize
}

fn png_width(bytes: &[u8]) -> Option<u32> {
    let width = bytes.get(16..20)?;
    Some(u32::from_be_bytes(width.try_into().ok()?))
}

/// The clouds of a pack in the 256 cells a side the game has.
pub fn cloud_mask(image: Image) -> Image {
    let (width, height) = (image.width, image.height);
    if width == height && width > 256 && width.is_multiple_of(256) {
        resample(&image, 256, 256)
    } else {
        image
    }
}

pub const CLOUDS_TEXTURE: &str = "assets/minecraft/textures/environment/clouds.png";
pub const UNDERWATER_TEXTURE: &str = "assets/minecraft/textures/misc/underwater.png";

fn parse_frame_ticks(meta: &[u8]) -> Option<u64> {
    let meta: serde_json::Value = serde_json::from_slice(meta).ok()?;
    let ticks = meta.get("animation")?.get("frametime")?.as_u64()?;
    Some(ticks.max(1))
}

/// The `frames` list of an animation, when every entry is a frame number (or `{"index": n}`).
fn parse_frame_order(meta: &[u8]) -> Option<Vec<usize>> {
    let meta: serde_json::Value = serde_json::from_slice(meta).ok()?;
    let frames = meta.get("animation")?.get("frames")?.as_array()?;
    let order: Option<Vec<usize>> = frames
        .iter()
        .map(|frame| {
            frame
                .as_u64()
                .or_else(|| frame.get("index").and_then(serde_json::Value::as_u64))
                .map(|n| n as usize)
        })
        .collect();
    order.filter(|order| !order.is_empty())
}

/// `image` (a stack of square frames) with its frames in `order`; `None` if one is missing.
fn reorder_frames(image: &Image, order: &[usize]) -> Option<Image> {
    let side = image.width as usize;
    if side == 0 || !(image.height as usize).is_multiple_of(side) {
        return None;
    }
    let frames = image.height as usize / side;
    let bytes = side * side * 4;
    let mut rgba = Vec::with_capacity(order.len() * bytes);
    for &n in order {
        if n >= frames {
            return None;
        }
        rgba.extend_from_slice(image.rgba.get(n * bytes..(n + 1) * bytes)?);
    }
    Some(Image {
        width: image.width,
        height: (order.len() * side) as u32,
        rgba,
    })
}

impl VersionJar {
    pub fn cloud_texture(&mut self) -> Result<Image> {
        self.usable_image(CLOUDS_TEXTURE, |image| Some(cloud_mask(image)))
    }

    pub fn underwater_texture(&mut self) -> Result<Image> {
        self.usable_image(UNDERWATER_TEXTURE, Some)
    }

    pub fn screen_overlay_textures(&mut self) -> [Option<Image>; 4] {
        [
            "assets/minecraft/textures/blocks/fire_layer_1.png",
            "assets/minecraft/textures/misc/pumpkinblur.png",
            "assets/minecraft/textures/blocks/portal.png",
            "assets/minecraft/textures/misc/vignette.png",
        ]
        .map(|path| {
            self.read(path)
                .and_then(|bytes| decode_png(&bytes))
                .map_err(|e| log::warn!("cannot load {path}: {e}"))
                .ok()
        })
    }

    /// One of the two animated fire strips of 1.21.x (`0` or `1`) and how many ticks each
    /// frame lasts.
    pub fn fire_texture(&mut self, index: u8) -> Option<(Image, u64)> {
        let path = format!("assets/minecraft/textures/block/fire_{index}.png");
        let image = self
            .read(&path)
            .and_then(|bytes| decode_png(&bytes))
            .map_err(|e| log::warn!("cannot load {path}: {e}"))
            .ok()?;
        let frame_ticks = self
            .read(&format!("{path}.mcmeta"))
            .ok()
            .and_then(|bytes| parse_frame_ticks(&bytes))
            .unwrap_or(1);
        // `frames` lists the order the frames play in (fire_0 starts at frame 16, so its flames
        // are half a cycle ahead of fire_1's): put them in that order.
        let image = self
            .read(&format!("{path}.mcmeta"))
            .ok()
            .and_then(|bytes| parse_frame_order(&bytes))
            .and_then(|order| reorder_frames(&image, &order))
            .unwrap_or(image);
        Some((image, frame_ticks))
    }

    pub fn shadow_texture(&mut self) -> Result<Image> {
        self.usable_image(SHADOW_TEXTURE, Some)
    }

    pub fn panorama_textures(&mut self) -> Result<[Image; 6]> {
        let mut raw = Vec::with_capacity(6);
        for index in 0..6 {
            let path =
                format!("assets/minecraft/textures/gui/title/background/panorama_{index}.png");
            raw.push(self.read(&path)?);
        }
        let images: Result<Vec<Image>> = raw.into_par_iter().map(|b| decode_png(&b)).collect();
        images?
            .try_into()
            .map_err(|_| Error::UnsupportedImage("panorama face count mismatch".to_string()))
    }
}

pub const ARMOUR_MATERIALS: [&str; 5] = ["leather", "chainmail", "iron", "diamond", "gold"];
pub const ARMOUR_WIDTH: u32 = 64;
pub const ARMOUR_HEIGHT: u32 = 32;
pub const ARMOUR_TEXTURES: usize = ARMOUR_MATERIALS.len() * 2 + 2;

impl VersionJar {
    pub fn armour_textures(&mut self) -> Vec<Option<Image>> {
        let mut paths = Vec::with_capacity(ARMOUR_TEXTURES);
        for material in ARMOUR_MATERIALS {
            for layer in 1..=2 {
                paths.push(format!(
                    "assets/minecraft/textures/models/armor/{material}_layer_{layer}.png"
                ));
            }
        }
        for layer in 1..=2 {
            paths.push(format!(
                "assets/minecraft/textures/models/armor/leather_layer_{layer}_overlay.png"
            ));
        }
        paths
            .iter()
            .map(|path| {
                let image = match self.read(path).and_then(|bytes| decode_png(&bytes)) {
                    Ok(image) => image,
                    Err(e) => {
                        log::warn!("cannot load armour texture {path}: {e}");
                        return None;
                    }
                };
                fit_texture(image, ARMOUR_WIDTH, ARMOUR_HEIGHT)
            })
            .collect()
    }
}

fn texture_stem<'a>(name: &'a str, dir: &str) -> Option<&'a str> {
    let stem = name.strip_prefix(dir)?.strip_suffix(".png")?;
    (!stem.is_empty() && !stem.contains('/')).then_some(stem)
}

pub fn encode_png(image: &Image) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&image.rgba)?;
    writer.finish()?;
    Ok(out)
}

/// A picture as a resource pack or the game has it.
#[derive(Debug, Clone)]
pub struct PackPicture {
    pub image: Image,
    /// The `.mcmeta` beside it.
    pub meta: Option<Vec<u8>>,
    /// Width and height of the game's own picture of this name.
    pub own_size: (u32, u32),
}

/// A picture of a resource pack. One wider or higher than [`MAX_IMAGE_SIZE`] is made smaller while
/// it is read, so that it costs no more memory than a large one and every use of it can hold it.
pub fn decode_png(bytes: &[u8]) -> Result<Image> {
    decode_png_up_to(bytes, MAX_IMAGE_SIZE)
}

/// [`decode_png`] for a block texture, whose strip of frames may be higher: the atlas takes one
/// frame of it at a time.
pub(crate) fn decode_strip_png(bytes: &[u8]) -> Result<Image> {
    decode_png_up_to(bytes, MAX_SOURCE_HEIGHT)
}

fn decode_png_up_to(bytes: &[u8], tallest: u32) -> Result<Image> {
    match png_size(bytes) {
        Some((width, height)) if width.max(height) > MAX_IMAGE_SIZE => {
            match shrink_by(width, height, tallest)? {
                1 => decode_png_limited(bytes, height.max(width)),
                by => decode_png_shrunk(bytes, by),
            }
        }
        _ => decode_png_limited(bytes, MAX_IMAGE_SIZE),
    }
}

/// By how much a picture too large to keep as it is gets smaller: a power of two, so that a strip
/// keeps square frames.
fn shrink_by(width: u32, height: u32, tallest: u32) -> Result<u32> {
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > MAX_SOURCE_WIDTH
        || height > MAX_SOURCE_HEIGHT
        || pixels > MAX_SOURCE_PIXELS
    {
        return Err(Error::UnsupportedImage(format!(
            "dimensions {width}x{height} out of range"
        )));
    }
    let mut by = 1;
    while width / by > MAX_IMAGE_SIZE
        || height / by > tallest
        || pixels / u64::from(by * by) > MAX_KEPT_PIXELS
    {
        by *= 2;
    }
    if width < by || height < by {
        return Err(Error::UnsupportedImage(format!(
            "dimensions {width}x{height} out of range"
        )));
    }
    Ok(by)
}

/// Every `by`th pixel of every `by`th row, read row by row.
fn decode_png_shrunk(bytes: &[u8], by: u32) -> Result<Image> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    if info.interlaced {
        return Err(Error::UnsupportedImage(
            "interlaced picture too large".to_string(),
        ));
    }
    let (width, height) = (info.width / by, info.height / by);
    let format = reader.output_color_type();
    let samples = format.0.samples();
    let pixels = width as usize * height as usize;
    let mut buf = Vec::with_capacity(pixels * samples);
    for y in 0..height * by {
        let row = reader
            .next_row()?
            .ok_or_else(|| Error::UnsupportedImage("picture ends early".to_string()))?;
        if !y.is_multiple_of(by) {
            continue;
        }
        let kept = row.data().chunks_exact(samples).step_by(by as usize);
        for pixel in kept.take(width as usize) {
            buf.extend_from_slice(pixel);
        }
    }
    Ok(Image {
        width,
        height,
        rgba: to_rgba(format, buf, pixels)?,
    })
}

/// Like `decode_png`, for pictures up to `max_edge` wide and high.
pub fn decode_png_limited(bytes: &[u8], max_edge: u32) -> Result<Image> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if width == 0 || height == 0 || width > max_edge || height > max_edge {
        return Err(Error::UnsupportedImage(format!(
            "dimensions {width}x{height} out of range"
        )));
    }
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| Error::UnsupportedImage("image too large".to_string()))?;
    let mut buf = vec![0u8; size];
    let frame = reader.next_frame(&mut buf)?;
    let len = frame.buffer_size();
    let pixels = width as usize * height as usize;

    buf.truncate(len);
    let rgba = to_rgba((frame.color_type, frame.bit_depth), buf, pixels)?;
    Ok(Image {
        width,
        height,
        rgba,
    })
}

fn to_rgba(
    format: (png::ColorType, png::BitDepth),
    buf: Vec<u8>,
    pixels: usize,
) -> Result<Vec<u8>> {
    let rgba = match format {
        (png::ColorType::Rgba, png::BitDepth::Eight) => buf,
        (png::ColorType::Rgb, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(pixels * 4);
            for &[r, g, b] in buf.as_chunks::<3>().0 {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        (png::ColorType::Grayscale, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(pixels * 4);
            for &g in &buf {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(pixels * 4);
            for &[g, a] in buf.as_chunks::<2>().0 {
                out.extend_from_slice(&[g, g, g, a]);
            }
            out
        }
        (color, depth) => {
            return Err(Error::UnsupportedImage(format!(
                "unexpected decoded format {color:?} {depth:?}"
            )));
        }
    };
    if rgba.len() != pixels * 4 {
        return Err(Error::UnsupportedImage(
            "pixel data size mismatch".to_string(),
        ));
    }
    Ok(rgba)
}

pub fn decode_png_corner(bytes: &[u8], width: u32, height: u32) -> Result<Image> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    let (full_width, full_height, interlaced) = (info.width, info.height, info.interlaced);
    if width == 0
        || height == 0
        || width > full_width
        || height > full_height
        || full_width > MAX_IMAGE_SIZE
        || full_height > MAX_IMAGE_SIZE
    {
        return Err(Error::UnsupportedImage(format!(
            "no {width}x{height} corner in {full_width}x{full_height}"
        )));
    }
    let pixels = width as usize * height as usize;
    let format = reader.output_color_type();
    let kept = format.0.samples() * width as usize;
    let mut buf = Vec::with_capacity(kept * height as usize);
    if interlaced {
        let whole = decode_png(bytes)?;
        let rgba = whole
            .rgba
            .chunks_exact(full_width as usize * 4)
            .take(height as usize)
            .flat_map(|row| &row[..width as usize * 4])
            .copied()
            .collect();
        return Ok(Image {
            width,
            height,
            rgba,
        });
    }
    for _ in 0..height {
        let row = reader
            .next_row()?
            .and_then(|row| row.data().get(..kept))
            .ok_or_else(|| Error::UnsupportedImage("picture ends early".to_string()))?;
        buf.extend_from_slice(row);
    }
    Ok(Image {
        width,
        height,
        rgba: to_rgba(format, buf, pixels)?,
    })
}

const DECODE_BATCH_COST: u64 = 128 * 1024 * 1024;
/// How many of the game's own block textures are held undecoded at once.
const READ_BATCH: usize = 256;
const READS_PER_JOB: usize = 16;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// The path, the texture's name and the bytes of a block texture.
type TextureFile = (String, String, Result<Vec<u8>>);
type Tiles = Vec<(String, Image)>;

/// The width and height a PNG file says it has.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let be = |at: usize| {
        bytes
            .get(at..at + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map(u32::from_be_bytes)
    };
    bytes
        .starts_with(&PNG_SIGNATURE)
        .then(|| be(16).zip(be(20)))
        .flatten()
}

fn png_decode_cost(bytes: &[u8]) -> u64 {
    let Some((w, h)) = png_size(bytes) else {
        return 0;
    };
    let by = if w.max(h) > MAX_IMAGE_SIZE {
        match shrink_by(w, h, MAX_SOURCE_HEIGHT) {
            Ok(by) => by,
            Err(_) => return 0,
        }
    } else {
        1
    };
    u64::from(w / by) * u64::from(h / by) * 8
}

/// Decodes the pictures in parallel and hands each to `take` in the order given. Only about
/// `DECODE_BATCH_COST` of files and pixels is in flight at a time.
fn decode_batched<K: Send>(
    files: impl Iterator<Item = (K, Vec<u8>)>,
    decode_one: fn(&[u8]) -> Result<Image>,
    mut take: impl FnMut(K, Result<Image>),
) {
    let mut decode = |batch: Vec<(K, Vec<u8>)>| {
        let decoded: Vec<(K, Result<Image>)> = batch
            .into_par_iter()
            .map(|(key, bytes)| (key, decode_one(&bytes)))
            .collect();
        for (key, image) in decoded {
            take(key, image);
        }
    };
    let mut batch = Vec::new();
    let mut batch_cost: u64 = 0;
    for (key, bytes) in files {
        let cost = png_decode_cost(&bytes).saturating_add(bytes.len() as u64);
        if !batch.is_empty() && batch_cost.saturating_add(cost) > DECODE_BATCH_COST {
            decode(std::mem::take(&mut batch));
            batch_cost = 0;
        }
        batch_cost = batch_cost.saturating_add(cost);
        batch.push((key, bytes));
    }
    decode(batch);
}

/// The textures, the files that cannot be read and the widest side the textures were kept at.
type Decoded = (Tiles, Vec<(String, String)>, u32);

/// Decodes the textures and shapes each with `fit`. When their first frames take more than
/// `budget`, or their further frames more than the animations may, all of them are made smaller.
/// The second list names the files that cannot be read, as path and texture name.
fn decode_textures(
    files: impl Iterator<Item = TextureFile>,
    budget: usize,
    batch_limit: u64,
    fit: impl Fn(Image) -> Image + Sync,
) -> Result<Decoded> {
    let mut tiles: Tiles = Vec::new();
    let mut broken = Vec::new();
    let mut used = [0, 0];
    let mut side = MAX_IMAGE_SIZE;
    let mut batch = Vec::new();
    let mut batch_cost: u64 = 0;
    let mut decode = |batch: Vec<(String, String, Vec<u8>)>, broken: &mut Vec<_>| {
        let decoded: Vec<(String, String, Option<Image>)> = batch
            .into_par_iter()
            .map(|(name, stem, bytes)| (name, stem, decode_strip_png(&bytes).ok().map(&fit)))
            .collect();
        for (name, stem, image) in decoded {
            let Some(image) = image else {
                broken.push((name, stem));
                continue;
            };
            let image = atlas::cut_to(image, side);
            let [first, rest] = texture_bytes(&image);
            used = [used[0] + first, used[1] + rest];
            tiles.push((stem, image));
            while used[0] > budget || used[1] > animation::MAX_ANIMATIONS_BYTES {
                if side <= atlas::SMALLEST_CUT {
                    return Err(Error::InvalidResourcePack(
                        "terrain texture budget exceeded",
                    ));
                }
                side /= 2;
                used = [0, 0];
                for (_, image) in &mut tiles {
                    let whole = std::mem::replace(
                        image,
                        Image {
                            width: 0,
                            height: 0,
                            rgba: Vec::new(),
                        },
                    );
                    *image = atlas::cut_to(whole, side);
                    let [first, rest] = texture_bytes(image);
                    used = [used[0] + first, used[1] + rest];
                }
            }
        }
        Ok(())
    };
    for (name, stem, bytes) in files {
        let Ok(bytes) = bytes else {
            broken.push((name, stem));
            continue;
        };
        let cost = png_decode_cost(&bytes).saturating_add(bytes.len() as u64);
        if !batch.is_empty() && batch_cost.saturating_add(cost) > batch_limit {
            decode(std::mem::take(&mut batch), &mut broken)?;
            batch_cost = 0;
        }
        batch_cost = batch_cost.saturating_add(cost);
        batch.push((name, stem, bytes));
    }
    decode(batch, &mut broken)?;
    Ok((tiles, broken, side))
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    #[test]
    fn particle_cells_grow_only_for_textures_finer_than_the_game_has() {
        for (widths, side) in [
            (&[8, 16, 32][..], 32),
            (&[8, 64], 64),
            (&[100], 128),
            (&[256, 1024], 256),
            (&[], 32),
        ] {
            assert_eq!(particle_cell(widths.iter().copied()), side, "{widths:?}");
        }
    }

    #[test]
    fn the_fire_frame_time_comes_from_the_animation_file() {
        assert_eq!(
            parse_frame_ticks(br#"{"animation":{"frametime":2}}"#),
            Some(2)
        );
        assert_eq!(
            parse_frame_ticks(br#"{"animation":{"frametime":0}}"#),
            Some(1)
        );
        assert_eq!(parse_frame_ticks(br#"{"animation":{}}"#), None);
        assert_eq!(parse_frame_ticks(b"not json"), None);
    }

    #[test]
    fn a_frame_list_reorders_the_strip() {
        let order = parse_frame_order(br#"{"animation":{"frames":[1,{"index":0}]}}"#).unwrap();
        assert_eq!(order, vec![1, 0]);
        assert_eq!(parse_frame_order(br#"{"animation":{}}"#), None);
        let mut rgba = vec![1u8; 4];
        rgba.extend_from_slice(&[2u8; 4]);
        let image = Image {
            width: 1,
            height: 2,
            rgba,
        };
        let flipped = reorder_frames(&image, &order).unwrap();
        assert_eq!(flipped.rgba, [2, 2, 2, 2, 1, 1, 1, 1]);
        assert!(reorder_frames(&image, &[2]).is_none());
    }

    fn encode(
        w: u32,
        h: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        palette: Option<(&[u8], &[u8])>,
        data: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(depth);
        if let Some((pal, trns)) = palette {
            enc.set_palette(pal.to_vec());
            enc.set_trns(trns.to_vec());
        }
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        out
    }

    pub(super) struct TempDir(pub(super) PathBuf);

    impl TempDir {
        pub(super) fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "mako-assets-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn write_jar(root: &Path, id: &str, entries: &[(&str, Vec<u8>)]) {
        let dir = root.join("versions").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let file = std::fs::File::create(dir.join(format!("{id}.jar"))).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn decodes_rgba() {
        let data = [1, 2, 3, 4, 5, 6, 7, 8];
        let png = encode(
            2,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &data,
        );
        let img = decode_png(&png).unwrap();
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.rgba, data);
    }

    #[test]
    fn encoded_png_decodes_to_the_same_pixels() {
        let image = Image {
            width: 3,
            height: 2,
            rgba: (0..24).collect(),
        };
        assert_eq!(decode_png(&encode_png(&image).unwrap()).unwrap(), image);
    }

    #[test]
    fn decodes_rgb() {
        let png = encode(
            2,
            1,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &[1, 2, 3, 4, 5, 6],
        );
        assert_eq!(decode_png(&png).unwrap().rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn decodes_gray_and_gray_alpha() {
        let gray = encode(
            2,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &[10, 20],
        );
        assert_eq!(
            decode_png(&gray).unwrap().rgba,
            [10, 10, 10, 255, 20, 20, 20, 255]
        );
        let ga = encode(
            1,
            1,
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Eight,
            None,
            &[30, 128],
        );
        assert_eq!(decode_png(&ga).unwrap().rgba, [30, 30, 30, 128]);
    }

    #[test]
    fn decodes_palette_with_transparency() {
        let png = encode(
            2,
            1,
            png::ColorType::Indexed,
            png::BitDepth::Eight,
            Some((&[255, 0, 0, 0, 255, 0], &[100])),
            &[0, 1],
        );
        assert_eq!(
            decode_png(&png).unwrap().rgba,
            [255, 0, 0, 100, 0, 255, 0, 255]
        );
    }

    #[test]
    fn decodes_sixteen_bit() {
        let png = encode(
            1,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Sixteen,
            None,
            &[0xFF, 0x00, 0x80, 0x00, 0x00, 0x00, 0xFF, 0xFF],
        );
        let img = decode_png(&png).unwrap();
        assert_eq!(img.rgba.len(), 4);
        assert_eq!(img.rgba[0], 0xFF);
        assert_eq!(img.rgba[3], 0xFF);
    }

    /// Old skins were uploaded in every form a picture editor writes.
    #[test]
    fn decodes_interlaced_pictures_and_few_bits_a_pixel() {
        // 64 x 64 in two colors, a square of the second at (40, 8), interlaced.
        const HEX: &str = "89504e470d0a1a0a0000000d4948445200000040000000400803000001eab0b17a00000006504c54\
            45c864320a141eb77aab51000000434944415458c3edd4310a00300843d178ff4b777672682c52ff\
            9b250411a524e4e1cac9a12da91dc5c6369db7b96255e500e0bd286e12c0db9f75f5543e080000ac\
            700085970041eb68d5840000000049454e44ae426082";
        let bytes: Vec<u8> = (0..HEX.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&HEX[i..i + 2], 16).unwrap())
            .collect();
        let image = decode_png(&bytes).unwrap();
        assert_eq!((image.width, image.height), (64, 64));
        for (i, pixel) in image.rgba.as_chunks::<4>().0.iter().enumerate() {
            let square = (40..48).contains(&(i % 64)) && (8..16).contains(&(i / 64));
            let color = if square { [10, 20, 30] } else { [200, 100, 50] };
            assert_eq!(pixel[..], [color[0], color[1], color[2], 255], "{i}");
        }

        let two_bits = encode(
            4,
            1,
            png::ColorType::Indexed,
            png::BitDepth::Two,
            Some((&[9, 8, 7, 200, 100, 50, 1, 2, 3], &[0])),
            &[0b00_01_10_01],
        );
        assert_eq!(
            decode_png(&two_bits).unwrap().rgba,
            [
                9, 8, 7, 0, 200, 100, 50, 255, 1, 2, 3, 255, 200, 100, 50, 255
            ]
        );
        let one_bit = encode(
            8,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::One,
            None,
            &[0b1000_0000],
        );
        assert_eq!(
            decode_png(&one_bit).unwrap().rgba[..8],
            [255, 255, 255, 255, 0, 0, 0, 255]
        );
    }

    #[test]
    fn rejects_garbage_and_oversized() {
        assert!(decode_png(b"not a png").is_err());
        let big = encode(
            MAX_SOURCE_WIDTH + 1,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &vec![0; MAX_SOURCE_WIDTH as usize + 1],
        );
        assert!(matches!(decode_png(&big), Err(Error::UnsupportedImage(_))));
        assert!(matches!(
            decode_png_limited(&big, MAX_IMAGE_SIZE),
            Err(Error::UnsupportedImage(_))
        ));
    }

    #[test]
    fn a_picture_too_large_to_keep_is_made_smaller_as_it_is_read() {
        let row: Vec<u8> = (0..8192u32).map(|x| (x / 2 % 251) as u8).collect();
        let wide = encode(
            8192,
            4,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &row.repeat(4),
        );
        let image = decode_png(&wide).unwrap();
        assert_eq!((image.width, image.height), (4096, 2));
        assert_eq!(image.rgba[4 * 300], (300 % 251) as u8);
        assert_eq!(png_decode_cost(&wide), 4096 * 2 * 8);
        let strip = |width, height| shrink_by(width, height, MAX_SOURCE_HEIGHT);
        assert_eq!(strip(16_384, 16_384).unwrap(), 4);
        assert_eq!(strip(2048, 65_536).unwrap(), 2);
        assert_eq!(strip(1024, 32_768).unwrap(), 1);
        assert_eq!(shrink_by(1024, 32_768, MAX_IMAGE_SIZE).unwrap(), 8);
        assert!(strip(16_384, 32_768).is_err());
        assert!(strip(8192, 1).is_err());
    }

    fn tile(edge: u32) -> Vec<u8> {
        encode(
            edge,
            edge,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &vec![9; (edge * edge * 4) as usize],
        )
    }

    fn files(count: usize, edge: u32) -> impl Iterator<Item = TextureFile> {
        (0..count).map(move |i| (format!("t{i}.png"), format!("t{i}"), Ok(tile(edge))))
    }

    fn decode_plain(
        files: impl Iterator<Item = TextureFile>,
        budget: usize,
        batch_limit: u64,
    ) -> Result<(Tiles, Vec<(String, String)>)> {
        decode_textures(files, budget, batch_limit, |image| image)
            .map(|(tiles, broken, _)| (tiles, broken))
    }

    fn stems(tiles: &[(String, Image)]) -> Vec<&str> {
        tiles.iter().map(|(stem, _)| stem.as_str()).collect()
    }

    #[test]
    fn textures_decode_in_order_across_batches_and_skip_broken_files() {
        for batch_limit in [1, 4 * 4 * 8 * 2, u64::MAX] {
            let mut list: Vec<TextureFile> = files(5, 4).collect();
            let missing = Err(Error::MissingFile("gone.png".into()));
            list.insert(4, ("gone.png".into(), "gone".into(), missing));
            list.insert(2, ("bad.png".into(), "bad".into(), Ok(b"not a png".into())));
            let (tiles, mut broken) =
                decode_plain(list.into_iter(), usize::MAX, batch_limit).unwrap();
            assert_eq!(stems(&tiles), ["t0", "t1", "t2", "t3", "t4"]);
            broken.sort();
            let broken: Vec<_> = broken.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(broken, ["bad.png", "gone.png"]);
        }
    }

    #[test]
    fn the_texture_budget_counts_decoded_bytes() {
        let each = 4 * 4 * 4;
        let (tiles, _) = decode_plain(files(3, 4), each * 3, 1).unwrap();
        assert_eq!(tiles.len(), 3);
        assert!(matches!(
            decode_plain(files(3, 4), each * 3 - 1, 1),
            Err(Error::InvalidResourcePack(_))
        ));
        assert!(matches!(
            decode_plain(files(3, 4), each * 3 - 1, u64::MAX),
            Err(Error::InvalidResourcePack(_))
        ));
    }

    #[test]
    fn textures_over_the_budget_are_all_made_smaller() {
        let each = 32 * 32 * 4;
        let (tiles, _, side) =
            decode_textures(files(3, 64), each * 3, u64::MAX, |image| image).unwrap();
        assert_eq!(side, 32);
        assert!(tiles.iter().all(|(_, image)| image.width == 32));
    }

    #[test]
    fn decoding_stops_reading_once_the_budget_is_exceeded() {
        let read = std::cell::Cell::new(0);
        let counted = files(50, 4).inspect(|_| read.set(read.get() + 1));
        let result = decode_plain(counted, 4 * 4 * 4 * 2, 1);
        assert!(matches!(result, Err(Error::InvalidResourcePack(_))));
        assert_eq!(read.get(), 4);
    }

    #[test]
    fn broken_files_count_toward_the_batch_limit() {
        let broken = (0..10).map(|i| -> TextureFile {
            (
                format!("bad{i}.png"),
                format!("bad{i}"),
                Ok(vec![0u8; 1 << 20]),
            )
        });
        let read = std::cell::Cell::new(0);
        let counted = files(3, 4)
            .chain(broken)
            .inspect(|_| read.set(read.get() + 1));
        let result = decode_plain(counted, 4 * 4 * 4 * 2, 4 << 20);
        assert!(matches!(result, Err(Error::InvalidResourcePack(_))));
        assert_eq!(read.get(), 7);
    }

    #[test]
    fn a_batch_is_limited_by_the_size_in_the_png_header() {
        assert_eq!(png_decode_cost(&tile(4)), 4 * 4 * 8);
        assert_eq!(png_decode_cost(b"not a png"), 0);
        let big = encode(
            MAX_SOURCE_WIDTH + 1,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &vec![0; MAX_SOURCE_WIDTH as usize + 1],
        );
        assert_eq!(png_decode_cost(&big), 0);
    }

    #[test]
    fn many_files_come_back_in_order() {
        let tmp = TempDir::new();
        let entries: Vec<(String, Vec<u8>)> = (0..200)
            .map(|i| (format!("data/{i}.txt"), vec![i as u8; 300]))
            .collect();
        let named: Vec<(&str, Vec<u8>)> = entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
            .collect();
        write_jar(&tmp.0, "1.8.9", &named);
        let jar = MinecraftDir::at(&tmp.0).version("1.8.9").unwrap();
        let mut paths: Vec<String> = entries.iter().map(|(name, _)| name.clone()).collect();
        paths.insert(50, "data/none.txt".into());
        let mut read = jar.read_all(&paths);
        assert!(matches!(read.remove(50), Err(Error::MissingFile(_))));
        for ((_, bytes), read) in entries.iter().zip(read) {
            assert_eq!(&read.unwrap(), bytes);
        }
    }

    #[test]
    fn files_are_found_by_any_name() {
        let tmp = TempDir::new();
        let files = [
            ("plain.txt", b"a".to_vec()),
            ("gr\u{fc}n.txt", b"b".to_vec()),
        ];
        write_jar(&tmp.0, "1.8.9", &files);
        let mut jar = MinecraftDir::at(&tmp.0).version("1.8.9").unwrap();
        assert_eq!(jar.read("plain.txt").unwrap(), b"a");
        assert_eq!(jar.read("gr\u{fc}n.txt").unwrap(), b"b");
        for missing in ["other.txt", "bl\u{e4}u.txt"] {
            assert!(matches!(jar.read(missing), Err(Error::MissingFile(_))));
        }
    }

    #[test]
    fn locate_prefers_env_override() {
        let tmp = TempDir::new();
        let dir = tmp.0.clone();
        let found = MinecraftDir::locate_with(|k| {
            (k == "MAKO_MINECRAFT_DIR").then(|| dir.clone().into_os_string())
        })
        .unwrap();
        assert_eq!(found.root(), tmp.0);
    }

    #[test]
    fn locate_fails_when_missing() {
        let missing = std::env::temp_dir().join("mako-assets-does-not-exist-xyz");
        let result = MinecraftDir::locate_with(|k| {
            (k == "MAKO_MINECRAFT_DIR").then(|| missing.clone().into_os_string())
        });
        assert!(matches!(result, Err(Error::MinecraftDirNotFound)));
        assert!(matches!(
            MinecraftDir::locate_with(|_| None),
            Err(Error::MinecraftDirNotFound)
        ));
    }

    #[test]
    fn locate_uses_platform_default() {
        let tmp = TempDir::new();
        let base = tmp.0.clone();
        let expected = if cfg!(windows) {
            base.join(".minecraft")
        } else if cfg!(target_os = "macos") {
            base.join("Library")
                .join("Application Support")
                .join("minecraft")
        } else {
            base.join(".minecraft")
        };
        std::fs::create_dir_all(&expected).unwrap();
        let found = MinecraftDir::locate_with(|k| {
            (k == "APPDATA" || k == "HOME").then(|| base.clone().into_os_string())
        })
        .unwrap();
        assert_eq!(found.root(), expected);
    }

    #[test]
    fn version_and_read() {
        let tmp = TempDir::new();
        write_jar(&tmp.0, "1.8.9", &[("a/b.txt", b"hello".to_vec())]);
        let dir = MinecraftDir::at(&tmp.0);
        let mut jar = dir.version("1.8.9").unwrap();
        assert_eq!(jar.read("a/b.txt").unwrap(), b"hello");
        assert!(matches!(jar.read("nope"), Err(Error::MissingFile(_))));
        assert!(matches!(
            dir.version("9.9.9"),
            Err(Error::VersionNotInstalled(_))
        ));
        assert!(matches!(
            dir.version("../1.8.9"),
            Err(Error::VersionNotInstalled(_))
        ));
    }

    #[test]
    fn metadata_helpers_locate_jar_asset_index_and_reports() {
        let tmp = TempDir::new();
        let dir = MinecraftDir::at(&tmp.0);
        assert!(!dir.has_version("1.21.11"));
        assert!(!dir.has_version("../1.21.11"));

        write_jar(&tmp.0, "1.21.11", &[("pack.mcmeta", b"{}".to_vec())]);
        assert!(dir.has_version("1.21.11"));
        assert!(matches!(
            dir.asset_index_for_version("1.21.11"),
            Err(Error::VersionNotInstalled(_))
        ));

        let json_path = dir.version_json_path("1.21.11").unwrap();
        std::fs::write(&json_path, br#"{"assetIndex":{"id":"29"},"assets":"29"}"#).unwrap();
        assert_eq!(dir.asset_index_for_version("1.21.11").unwrap(), "29");

        std::fs::write(&json_path, br#"{"assets":"legacy"}"#).unwrap();
        assert_eq!(dir.asset_index_for_version("1.21.11").unwrap(), "legacy");

        std::fs::write(&json_path, br#"{"assetIndex":{"id":"../bad"}}"#).unwrap();
        assert!(matches!(
            dir.asset_index_for_version("1.21.11"),
            Err(Error::InvalidMetadata(_))
        ));

        assert_eq!(dir.blocks_report_path("1.21.11"), None);
        assert_eq!(dir.blocks_report_path("../1.21.11"), None);
        let shared = tmp.0.join("reports/blocks.json");
        std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
        std::fs::write(&shared, b"{}").unwrap();
        assert_eq!(dir.blocks_report_path("1.21.11"), Some(shared));

        let versioned = tmp.0.join("versions/1.21.11/reports/blocks.json");
        std::fs::create_dir_all(versioned.parent().unwrap()).unwrap();
        std::fs::write(&versioned, b"{}").unwrap();
        assert_eq!(dir.blocks_report_path("1.21.11"), Some(versioned));

        assert_eq!(dir.registries_report_path("1.21.11"), None);
        assert_eq!(dir.registries_report_path("../1.21.11"), None);
        let registries = tmp.0.join("versions/1.21.11/reports/registries.json");
        std::fs::write(&registries, b"{}").unwrap();
        assert_eq!(dir.registries_report_path("1.21.11"), Some(registries));
    }

    #[test]
    fn block_atlas_from_jar_supports_both_dirs() {
        let tile = |v: u8| {
            encode(
                2,
                2,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                None,
                &[v; 16],
            )
        };
        for sub in ["blocks", "block"] {
            let tmp = TempDir::new();
            let prefix = format!("assets/minecraft/textures/{sub}/");
            write_jar(
                &tmp.0,
                "v",
                &[
                    (&format!("{prefix}dirt.png"), tile(1)),
                    (&format!("{prefix}stone.png"), tile(2)),
                    (&format!("{prefix}stone.png.mcmeta"), b"{}".to_vec()),
                    (&format!("{prefix}sub/ignored.png"), tile(3)),
                    ("assets/minecraft/textures/items/apple.png", tile(4)),
                ],
            );
            let atlas = MinecraftDir::at(&tmp.0)
                .version("v")
                .unwrap()
                .block_atlas()
                .unwrap();
            let mut keys: Vec<_> = atlas.tiles.keys().cloned().collect();
            keys.sort();
            assert_eq!(keys, ["dirt", "stone"]);
        }
    }

    #[test]
    fn default_skins_must_be_64_square() {
        let skin = |w: u32, h: u32| {
            encode(
                w,
                h,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                None,
                &vec![7; (w * h * 4) as usize],
            )
        };
        let tmp = TempDir::new();
        write_jar(
            &tmp.0,
            "ok",
            &[(STEVE_SKIN, skin(64, 64)), (ALEX_SKIN, skin(64, 64))],
        );
        let (steve, alex) = MinecraftDir::at(&tmp.0)
            .version("ok")
            .unwrap()
            .default_skins()
            .unwrap();
        assert_eq!((steve.width, alex.height), (64, 64));
        write_jar(
            &tmp.0,
            "old",
            &[(STEVE_SKIN, skin(64, 32)), (ALEX_SKIN, skin(64, 64))],
        );
        let mut jar = MinecraftDir::at(&tmp.0).version("old").unwrap();
        assert!(matches!(
            jar.default_skins(),
            Err(Error::UnsupportedImage(_))
        ));
        write_jar(&tmp.0, "none", &[(STEVE_SKIN, skin(64, 64))]);
        let mut jar = MinecraftDir::at(&tmp.0).version("none").unwrap();
        assert!(matches!(jar.default_skins(), Err(Error::MissingFile(_))));
    }

    #[test]
    fn armour_textures_load_by_material_and_skip_bad_sizes() {
        let image = |w: u32, h: u32| {
            encode(
                w,
                h,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                None,
                &vec![9; (w * h * 4) as usize],
            )
        };
        let dir = "assets/minecraft/textures/models/armor/";
        let tmp = TempDir::new();
        write_jar(
            &tmp.0,
            "armour",
            &[
                (&format!("{dir}iron_layer_1.png"), image(64, 32)),
                (&format!("{dir}iron_layer_2.png"), image(64, 64)),
                (&format!("{dir}leather_layer_2_overlay.png"), image(64, 32)),
            ],
        );
        let textures = MinecraftDir::at(&tmp.0)
            .version("armour")
            .unwrap()
            .armour_textures();
        assert_eq!(textures.len(), ARMOUR_TEXTURES);
        assert!(textures[4].is_some());
        assert!(textures[5].is_none());
        assert!(textures[ARMOUR_TEXTURES - 1].is_some());
        assert_eq!(textures.iter().flatten().count(), 2);
    }

    #[test]
    fn banner_slots_stay_inside_the_atlas_and_clear_the_galactic_font() {
        let font_right = GUI_GALACTIC.x + GUI_GALACTIC.size;
        let font_bottom = GUI_GALACTIC.y + GUI_GALACTIC.size;
        let mut seen = std::collections::HashSet::new();
        for slot in 0..BANNER_SLOTS {
            let (x, y) = banner_slot_origin(slot).unwrap();
            assert!(x + BANNER_CELL <= GUI_ATLAS_SIZE);
            assert!(y + BANNER_CELL <= GUI_WINDOWS_TOP);
            assert!(y >= GUI_GALACTIC.y);
            assert!(x >= font_right || y >= font_bottom);
            assert!(seen.insert((x, y)));
        }
        assert!(banner_slot_origin(BANNER_SLOTS).is_none());
    }
    #[test]
    #[ignore]
    fn real_jar_block_atlas() {
        let dir = MinecraftDir::locate().unwrap();
        let mut jar = dir.version("1.8.9").unwrap();
        let atlas = jar.block_atlas().unwrap();
        for name in [
            "grass_top",
            "grass_side",
            "grass_side_overlay",
            "dirt",
            "stone",
        ] {
            assert!(atlas.tiles.contains_key(name), "missing {name}");
        }
        println!(
            "tiles={} atlas={}x{}",
            atlas.tiles.len(),
            atlas.image.width,
            atlas.image.height
        );
    }
}

#[cfg(test)]
mod pack_tests;
