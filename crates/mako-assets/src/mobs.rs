use rayon::prelude::*;
use serde_json::Value;

use crate::{Image, VersionJar, decode_png};

pub const MOB_AREA_WIDTH: u32 = 1024;
pub const MOB_AREA_HEIGHT: u32 = 2048;
pub const GLINT_SIZE: u32 = 64;
const MAP_BACKGROUND_TEXTURE: &str = "assets/minecraft/textures/map/map_background.png";
const MAP_ICONS_TEXTURE: &str = "assets/minecraft/textures/map/map_icons.png";
const FORCEFIELD_TEXTURE: &str = "assets/minecraft/textures/misc/forcefield.png";
pub const GLINT_TEXTURE: &str = "assets/minecraft/textures/misc/enchanted_item_glint.png";
/// The 1.21.11 jar's glint (the 1.8.9 name above is not in it): 128 x 128.
pub const GLINT_TEXTURE_V774: &str = "assets/minecraft/textures/misc/enchanted_glint_item.png";
const ARMOUR_GLINT_TEXTURE_V774: &str = "assets/minecraft/textures/misc/enchanted_glint_armor.png";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MobTextureSpec {
    pub path: &'static str,
    pub width: u32,
    pub height: u32,
}

macro_rules! mob_textures {
    ($($name:ident => $path:literal, $w:literal, $h:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub enum MobTexture {
            $($name,)*
        }

        pub const MOB_TEXTURE_COUNT: usize = [$(MobTexture::$name,)*].len();

        pub const MOB_TEXTURES: [MobTextureSpec; MOB_TEXTURE_COUNT] = [
            $(MobTextureSpec {
                path: concat!("assets/minecraft/textures/", $path),
                width: $w,
                height: $h,
            },)*
        ];
    };
}

mob_textures! {
    Dragon => "entity/enderdragon/dragon.png", 256, 256;
    Paintings => "painting/paintings_kristoffer_zetterstrand.png", 256, 256;
    FireLow => "blocks/fire_layer_0.png", 16, 512;
    FireHigh => "blocks/fire_layer_1.png", 16, 512;
    IronGolem => "entity/iron_golem.png", 128, 128;
    Witch => "entity/witch.png", 64, 128;
    Boat => "entity/boat.png", 64, 32;
    Zombie => "entity/zombie/zombie.png", 64, 64;
    ZombiePigman => "entity/zombie_pigman.png", 64, 64;
    Villager => "entity/villager/villager.png", 64, 64;
    VillagerFarmer => "entity/villager/farmer.png", 64, 64;
    VillagerLibrarian => "entity/villager/librarian.png", 64, 64;
    VillagerPriest => "entity/villager/priest.png", 64, 64;
    VillagerSmith => "entity/villager/smith.png", 64, 64;
    VillagerButcher => "entity/villager/butcher.png", 64, 64;
    Bat => "entity/bat.png", 64, 64;
    Guardian => "entity/guardian.png", 64, 64;
    GuardianElder => "entity/guardian_elder.png", 64, 64;
    GuardianBeam => "entity/guardian_beam.png", 32, 32;
    Snowman => "entity/snowman.png", 64, 64;
    ArmorStand => "entity/armorstand/wood.png", 64, 64;
    ExperienceOrb => "entity/experience_orb.png", 64, 64;
    HorseWhite => "entity/horse/horse_white.png", 128, 128;
    HorseCreamy => "entity/horse/horse_creamy.png", 128, 128;
    HorseChestnut => "entity/horse/horse_chestnut.png", 128, 128;
    HorseBrown => "entity/horse/horse_brown.png", 128, 128;
    HorseBlack => "entity/horse/horse_black.png", 128, 128;
    HorseGray => "entity/horse/horse_gray.png", 128, 128;
    HorseDarkBrown => "entity/horse/horse_darkbrown.png", 128, 128;
    Donkey => "entity/horse/donkey.png", 128, 128;
    Mule => "entity/horse/mule.png", 128, 128;
    HorseZombie => "entity/horse/horse_zombie.png", 128, 128;
    HorseSkeleton => "entity/horse/horse_skeleton.png", 128, 128;
    Skeleton => "entity/skeleton/skeleton.png", 64, 32;
    WitherSkeleton => "entity/skeleton/wither_skeleton.png", 64, 32;
    Creeper => "entity/creeper/creeper.png", 64, 32;
    CreeperArmor => "entity/creeper/creeper_armor.png", 64, 32;
    Spider => "entity/spider/spider.png", 64, 32;
    SpiderEyes => "entity/spider_eyes.png", 64, 32;
    CaveSpider => "entity/spider/cave_spider.png", 64, 32;
    Enderman => "entity/enderman/enderman.png", 64, 32;
    EndermanEyes => "entity/enderman/enderman_eyes.png", 64, 32;
    Pig => "entity/pig/pig.png", 64, 32;
    PigSaddle => "entity/pig/pig_saddle.png", 64, 32;
    Cow => "entity/cow/cow.png", 64, 32;
    Mooshroom => "entity/cow/mooshroom.png", 64, 32;
    Sheep => "entity/sheep/sheep.png", 64, 32;
    SheepFur => "entity/sheep/sheep_fur.png", 64, 32;
    Chicken => "entity/chicken.png", 64, 32;
    Wolf => "entity/wolf/wolf.png", 64, 32;
    WolfTame => "entity/wolf/wolf_tame.png", 64, 32;
    WolfAngry => "entity/wolf/wolf_angry.png", 64, 32;
    WolfCollar => "entity/wolf/wolf_collar.png", 64, 32;
    Slime => "entity/slime/slime.png", 64, 32;
    MagmaCube => "entity/slime/magmacube.png", 64, 32;
    Squid => "entity/squid.png", 64, 32;
    Blaze => "entity/blaze.png", 64, 32;
    Ghast => "entity/ghast/ghast.png", 64, 32;
    GhastShooting => "entity/ghast/ghast_shooting.png", 64, 32;
    Silverfish => "entity/silverfish.png", 64, 32;
    Endermite => "entity/endermite.png", 64, 32;
    Ocelot => "entity/cat/ocelot.png", 64, 32;
    CatBlack => "entity/cat/black.png", 64, 32;
    CatRed => "entity/cat/red.png", 64, 32;
    CatSiamese => "entity/cat/siamese.png", 64, 32;
    RabbitBrown => "entity/rabbit/brown.png", 64, 32;
    RabbitWhite => "entity/rabbit/white.png", 64, 32;
    RabbitBlack => "entity/rabbit/black.png", 64, 32;
    RabbitSplotched => "entity/rabbit/white_splotched.png", 64, 32;
    RabbitGold => "entity/rabbit/gold.png", 64, 32;
    RabbitSalt => "entity/rabbit/salt.png", 64, 32;
    RabbitKiller => "entity/rabbit/caerbannog.png", 64, 32;
    Wither => "entity/wither/wither.png", 64, 32;
    Minecart => "entity/minecart.png", 64, 32;
    ItemFrameBack => "blocks/itemframe_background.png", 16, 16;
    Planks => "blocks/planks_oak.png", 16, 16;
    HorseMarkWhite => "entity/horse/horse_markings_white.png", 128, 128;
    HorseMarkWhitefield => "entity/horse/horse_markings_whitefield.png", 128, 128;
    HorseMarkWhiteDots => "entity/horse/horse_markings_whitedots.png", 128, 128;
    HorseMarkBlackDots => "entity/horse/horse_markings_blackdots.png", 128, 128;
    HorseArmorIron => "entity/horse/armor/horse_armor_iron.png", 128, 128;
    HorseArmorGold => "entity/horse/armor/horse_armor_gold.png", 128, 128;
    HorseArmorDiamond => "entity/horse/armor/horse_armor_diamond.png", 128, 128;
    WitherArmor => "entity/wither/wither_armor.png", 64, 32;
    WitherInvulnerable => "entity/wither/wither_invulnerable.png", 64, 32;
    LeashKnot => "entity/lead_knot.png", 32, 32;
    EnchantBook => "entity/enchanting_table_book.png", 64, 32;
    Arrow => "entity/arrow.png", 32, 32;
}

impl MobTexture {
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn spec(self) -> MobTextureSpec {
        MOB_TEXTURES[self as usize]
    }

    pub const fn origin(self) -> (u32, u32) {
        MOB_ORIGINS[self as usize]
    }

    pub const fn size(self) -> (u32, u32) {
        let spec = MOB_TEXTURES[self as usize];
        (spec.width, spec.height)
    }
}

const fn pack() -> [(u32, u32); MOB_TEXTURE_COUNT] {
    let mut origins = [(0, 0); MOB_TEXTURE_COUNT];
    let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
    let mut i = 0;
    while i < MOB_TEXTURE_COUNT {
        let spec = MOB_TEXTURES[i];
        if x + spec.width > MOB_AREA_WIDTH {
            y += row;
            x = 0;
            row = 0;
        }
        origins[i] = (x, y);
        x += spec.width;
        if spec.height > row {
            row = spec.height;
        }
        i += 1;
    }
    assert!(y + row <= MOB_AREA_HEIGHT);
    origins
}

/// Each texel is the average of what it covers in `image`, or the one it falls on in a
/// smaller picture.
fn glint_square(image: Image) -> Option<Image> {
    let (side, size) = (image.width as usize, GLINT_SIZE as usize);
    if side == 0 || image.height as usize != side || image.rgba.len() != side * side * 4 {
        return None;
    }
    if side == size {
        return Some(image);
    }
    let span = |at: usize| {
        let from = at * side / size;
        from..((at + 1) * side / size).max(from + 1)
    };
    let mut rgba = vec![0u8; size * size * 4];
    for (at, texel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (xs, ys) = (span(at % size), span(at / size));
        let count = (xs.len() * ys.len()) as u64;
        for (c, out) in texel.iter_mut().enumerate() {
            let sum: u64 = ys
                .clone()
                .flat_map(|y| xs.clone().map(move |x| (y * side + x) * 4 + c))
                .map(|i| u64::from(image.rgba[i]))
                .sum();
            *out = ((sum + count / 2) / count) as u8;
        }
    }
    Some(Image {
        width: GLINT_SIZE,
        height: GLINT_SIZE,
        rgba,
    })
}

pub const MOB_ORIGINS: [(u32, u32); MOB_TEXTURE_COUNT] = pack();

impl VersionJar {
    /// The 1.8.9 glint as a [`GLINT_SIZE`] square, also from a pack that has another size.
    pub fn glint_texture(&mut self) -> Option<Image> {
        let image = self
            .read(GLINT_TEXTURE)
            .and_then(|bytes| decode_png(&bytes))
            .ok()?;
        glint_square(image)
    }

    /// The 1.21.11 enchantment glint as a [`GLINT_SIZE`] square: the jar's 128 x 128 picture with
    /// every 2 x 2 texels averaged (a 64 x 64 one is taken as it is).
    pub fn glint_texture_v774(&mut self) -> Option<Image> {
        self.glint_picture(GLINT_TEXTURE_V774)
    }

    /// The same for the 1.21.11 glint over worn armour.
    pub fn armour_glint_texture_v774(&mut self) -> Option<Image> {
        self.glint_picture(ARMOUR_GLINT_TEXTURE_V774)
    }

    fn glint_picture(&mut self, path: &str) -> Option<Image> {
        let image = self.read(path).and_then(|bytes| decode_png(&bytes)).ok()?;
        let side = image.width;
        if image.height != side || image.rgba.len() != (side * side * 4) as usize {
            return None;
        }
        if side == GLINT_SIZE {
            return Some(image);
        }
        if side != GLINT_SIZE * 2 {
            return None;
        }
        let size = GLINT_SIZE as usize;
        let mut rgba = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..size {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| {
                        u32::from(image.rgba[((y * 2 + dy) * size * 2 + x * 2 + dx) * 4 + c])
                    };
                    rgba[(y * size + x) * 4 + c] =
                        ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
                }
            }
        }
        Some(Image {
            width: GLINT_SIZE,
            height: GLINT_SIZE,
            rgba,
        })
    }

    pub fn map_art(&mut self) -> Option<[Image; 3]> {
        let mut load = |path: &str| {
            self.read(path)
                .and_then(|bytes| decode_png(&bytes))
                .ok()
                .filter(|image| image.width > 0 && image.height >= image.width)
        };
        Some([
            load(MAP_BACKGROUND_TEXTURE)?,
            load(MAP_ICONS_TEXTURE)?,
            load(FORCEFIELD_TEXTURE)?,
        ])
    }

    pub fn entity_texture(&mut self, path: &str, width: u32, height: u32) -> Option<Image> {
        if !path.starts_with("assets/minecraft/textures/entity/") || path.contains("..") {
            return None;
        }
        let image = match self.read(path).and_then(|bytes| decode_png(&bytes)) {
            Ok(image) => image,
            Err(e) => {
                log::warn!("cannot load entity texture {path}: {e}");
                return None;
            }
        };
        crop_sized(image, path, width, height)
    }

    /// `entity_texture` for many at once, decoded in parallel; the answers are in the order asked.
    pub fn entity_textures(&mut self, wanted: &[(&str, u32, u32)]) -> Vec<Option<Image>> {
        let mut images = vec![None; wanted.len()];
        let files = wanted.iter().enumerate().filter_map(|(at, &(path, ..))| {
            if !path.starts_with("assets/minecraft/textures/entity/") || path.contains("..") {
                return None;
            }
            self.read(path)
                .map_err(|e| log::warn!("cannot load entity texture {path}: {e}"))
                .ok()
                .map(|bytes| (at, bytes))
        });
        crate::decode_batched(files, |at, image| {
            let (path, width, height) = wanted[at];
            match image {
                Ok(image) => images[at] = crop_sized(image, path, width, height),
                Err(e) => log::warn!("cannot load entity texture {path}: {e}"),
            }
        });
        images
    }

    pub fn mob_textures(&mut self) -> Vec<Option<Image>> {
        let raw: Vec<_> = MOB_TEXTURES
            .iter()
            .enumerate()
            .map(|(index, spec)| {
                let is_fire =
                    index == MobTexture::FireLow.index() || index == MobTexture::FireHigh.index();
                if is_fire {
                    let (bytes, meta) = self.read_top_with_meta(spec.path);
                    (true, spec, bytes, meta)
                } else {
                    (false, spec, self.read(spec.path), None)
                }
            })
            .collect();
        let mut images: Vec<Option<Image>> = raw
            .into_par_iter()
            .map(|(is_fire, spec, bytes, meta)| {
                let image = match bytes.and_then(|bytes| decode_png(&bytes)) {
                    Ok(image) => image,
                    Err(e) => {
                        log::warn!("cannot load mob texture {}: {e}", spec.path);
                        return None;
                    }
                };
                if is_fire {
                    fit_fire_strip(image, meta.as_deref(), spec.path, spec.width, spec.height)
                } else {
                    crop_frame(image, spec)
                }
            })
            .collect();
        if !self.packs.is_empty() {
            for (index, slot) in images.iter_mut().enumerate() {
                if slot.is_some() {
                    continue;
                }
                let spec = &MOB_TEXTURES[index];
                let is_fire =
                    index == MobTexture::FireLow.index() || index == MobTexture::FireHigh.index();
                *slot = if is_fire {
                    self.fallback_fire_strip(spec)
                } else {
                    self.usable_image(spec.path, |image| crop_frame(image, spec))
                        .ok()
                };
            }
        }
        images
    }

    /// Reads `path` and its paired `.mcmeta` from the same topmost pack (or base jar) so a pack's
    /// texture is never paired with an unrelated `.mcmeta` from a lower layer.
    fn read_top_with_meta(&mut self, path: &str) -> (crate::Result<Vec<u8>>, Option<Vec<u8>>) {
        let meta_path = format!("{path}.mcmeta");
        for pack in self.packs.iter().rev().filter(|pack| pack.contains(path)) {
            match pack.read(path) {
                Err(crate::Error::MissingFile(_)) => {}
                bytes => return (bytes, pack.read(&meta_path).ok()),
            }
        }
        (self.read_base(path), self.read_base(&meta_path).ok())
    }

    /// Falls back through lower packs and the base jar when the topmost fire strip cannot be used.
    fn fallback_fire_strip(&mut self, spec: &MobTextureSpec) -> Option<Image> {
        let meta_path = format!("{}.mcmeta", spec.path);
        for pack in self
            .packs
            .iter()
            .rev()
            .filter(|pack| pack.contains(spec.path))
        {
            let Ok(image) = pack.read(spec.path).and_then(|bytes| decode_png(&bytes)) else {
                continue;
            };
            let meta = pack.read(&meta_path).ok();
            if let Some(fitted) =
                fit_fire_strip(image, meta.as_deref(), spec.path, spec.width, spec.height)
            {
                return Some(fitted);
            }
        }
        let image = self
            .read_base(spec.path)
            .and_then(|bytes| decode_png(&bytes))
            .ok()?;
        let meta = self.read_base(&meta_path).ok();
        fit_fire_strip(image, meta.as_deref(), spec.path, spec.width, spec.height)
    }
}

/// Parses optional `.mcmeta` `animation.frames` indices for a vertical strip with `frame_count`
/// square frames, capped at `limit` slots.
fn fire_frame_sequence(mcmeta: Option<&[u8]>, frame_count: usize, limit: usize) -> Vec<usize> {
    let parsed = mcmeta.and_then(|bytes| {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let animation = value.get("animation")?;
        let default_time = animation
            .get("frametime")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .clamp(1, limit as u64) as usize;
        let list = animation.get("frames")?.as_array()?;
        let mut seq = Vec::new();
        for entry in list {
            let (index, time) = match entry {
                Value::Number(n) => (usize::try_from(n.as_u64()?).ok()?, default_time),
                Value::Object(o) => {
                    let index = usize::try_from(o.get("index")?.as_u64()?).ok()?;
                    let time = o
                        .get("time")
                        .and_then(Value::as_u64)
                        .map_or(default_time, |t| t.clamp(1, limit as u64) as usize);
                    (index, time)
                }
                _ => continue,
            };
            if index < frame_count {
                for _ in 0..time {
                    seq.push(index);
                    if seq.len() >= limit {
                        return Some(seq);
                    }
                }
            }
        }
        (!seq.is_empty()).then_some(seq)
    });
    parsed.unwrap_or_else(|| (0..frame_count.min(limit)).collect())
}

/// Fits an animated vertical fire strip of any square frame size and frame count (e.g. 16-frame
/// 64x1024 or static 16x16) into the fixed `width` x `height` entity-fire slot (32 frames of 16x16).
fn fit_fire_strip(
    image: Image,
    mcmeta: Option<&[u8]>,
    path: &str,
    width: u32,
    height: u32,
) -> Option<Image> {
    let valid = width > 0
        && height > 0
        && height.is_multiple_of(width)
        && image.width > 0
        && image.height >= image.width
        && image.height.is_multiple_of(image.width)
        && image.rgba.len() == image.width as usize * image.height as usize * 4;
    if !valid {
        log::warn!(
            "mob texture {path} is {}x{}, expected a vertical strip of square frames",
            image.width,
            image.height,
        );
        return None;
    }
    let slots = (height / width) as usize;
    let frame_count = (image.height / image.width) as usize;
    let sequence = fire_frame_sequence(mcmeta, frame_count, slots);
    if image.width == width
        && image.height == height
        && sequence.len() == slots
        && sequence.iter().enumerate().all(|(i, &f)| i == f)
    {
        return Some(image);
    }
    let src_w = image.width as usize;
    let dst_w = width as usize;
    let frame_bytes = dst_w * dst_w * 4;
    let mut scaled_cache: Vec<Option<Vec<u8>>> = vec![None; frame_count];
    let mut rgba = Vec::with_capacity(slots * frame_bytes);
    for slot in 0..slots {
        let frame_idx = sequence[slot % sequence.len()];
        let frame = scaled_cache[frame_idx].get_or_insert_with(|| {
            if src_w == dst_w {
                let start = frame_idx * frame_bytes;
                image.rgba[start..start + frame_bytes].to_vec()
            } else {
                let top = frame_idx * src_w;
                let mut out = Vec::with_capacity(frame_bytes);
                for y in 0..dst_w {
                    let sy = top + y * src_w / dst_w;
                    let row = sy * src_w;
                    for x in 0..dst_w {
                        let sx = x * src_w / dst_w;
                        let at = (row + sx) * 4;
                        out.extend_from_slice(&image.rgba[at..at + 4]);
                    }
                }
                out
            }
        });
        rgba.extend_from_slice(frame);
    }
    Some(Image {
        width,
        height,
        rgba,
    })
}

fn double(image: &Image) -> Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut rgba = Vec::with_capacity(w * h * 16);
    for y in 0..h * 2 {
        for x in 0..w * 2 {
            let at = ((y / 2) * w + x / 2) * 4;
            rgba.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }
    Image {
        width: image.width * 2,
        height: image.height * 2,
        rgba,
    }
}

fn shrink(image: &Image, factor: u32) -> Image {
    let (width, height) = (image.width / factor, image.height / factor);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let at = ((y * factor * image.width + x * factor) * 4) as usize;
            rgba.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

fn crop_frame(image: Image, spec: &MobTextureSpec) -> Option<Image> {
    crop_sized(image, spec.path, spec.width, spec.height)
}

fn crop_sized(image: Image, path: &str, width: u32, height: u32) -> Option<Image> {
    let factor = image.width.checked_div(width).unwrap_or(0);
    let image = if factor > 1
        && image.width.is_multiple_of(width)
        && image.height == height * factor
        && image.rgba.len() == (image.width * image.height * 4) as usize
    {
        shrink(&image, factor)
    } else {
        image
    };
    let image = if image.width * 2 == width
        && image.height * 2 == height
        && image.rgba.len() == (image.width * image.height * 4) as usize
    {
        double(&image)
    } else {
        image
    };
    let fits = width > 0
        && height > 0
        && image.width == width
        && image.height >= height
        && image.height.is_multiple_of(height)
        && image.rgba.len() == (image.width * image.height * 4) as usize;
    if !fits {
        log::warn!(
            "mob texture {path} is {}x{}, expected {width}x{height}",
            image.width,
            image.height,
        );
        return None;
    }
    let keep = (width * height * 4) as usize;
    let mut rgba = image.rgba;
    rgba.truncate(keep);
    Some(Image {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glint_picture_of_any_square_size_becomes_the_clients() {
        let picture = |side: u32| Image {
            width: side,
            height: side,
            rgba: (0..side * side)
                .flat_map(|i| [(i % side % 2 * 200) as u8, 0, 0, 255])
                .collect(),
        };
        for side in [16, 64, 128, 256] {
            let square = glint_square(picture(side)).unwrap();
            assert_eq!((square.width, square.height), (GLINT_SIZE, GLINT_SIZE));
            assert_eq!(square.rgba.len(), (GLINT_SIZE * GLINT_SIZE * 4) as usize);
        }
        assert_eq!(
            glint_square(picture(128)).unwrap().rgba[..4],
            [100, 0, 0, 255]
        );
        assert_eq!(glint_square(picture(64)).unwrap(), picture(64));
        let mut strip = picture(64);
        strip.height = 128;
        assert!(glint_square(strip).is_none());
    }

    #[test]
    fn packed_textures_do_not_overlap_and_fit_the_area() {
        for (i, a) in MOB_TEXTURES.iter().enumerate() {
            let (ax, ay) = MOB_ORIGINS[i];
            assert!(ax + a.width <= MOB_AREA_WIDTH && ay + a.height <= MOB_AREA_HEIGHT);
            for (j, b) in MOB_TEXTURES.iter().enumerate().skip(i + 1) {
                let (bx, by) = MOB_ORIGINS[j];
                let apart = ax + a.width <= bx
                    || bx + b.width <= ax
                    || ay + a.height <= by
                    || by + b.height <= ay;
                assert!(apart, "{} overlaps {}", a.path, b.path);
            }
        }
    }

    #[test]
    fn texture_paths_are_unique_png_files() {
        let mut paths: Vec<_> = MOB_TEXTURES.iter().map(|s| s.path).collect();
        assert!(paths.iter().all(|p| p.ends_with(".png")));
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), MOB_TEXTURE_COUNT);
    }

    #[test]
    fn enum_indexes_follow_the_table() {
        assert_eq!(MobTexture::Dragon.index(), 0);
        assert_eq!(MobTexture::Zombie.spec().width, 64);
        assert!(
            MobTexture::Zombie
                .spec()
                .path
                .ends_with("zombie/zombie.png")
        );
        assert_eq!(MobTexture::Arrow.index(), MOB_TEXTURE_COUNT - 1);
    }

    #[test]
    fn half_size_layers_are_doubled_to_the_model_size() {
        let spec = MobTextureSpec {
            path: "x.png",
            width: 4,
            height: 4,
        };
        let small = Image {
            width: 2,
            height: 2,
            rgba: (0..16).collect(),
        };
        let big = crop_frame(small, &spec).unwrap();
        assert_eq!((big.width, big.height), (4, 4));
        assert_eq!(&big.rgba[0..4], &[0, 1, 2, 3]);
        assert_eq!(&big.rgba[4..8], &[0, 1, 2, 3]);
        assert_eq!(&big.rgba[32..36], &[8, 9, 10, 11]);
        assert_eq!(&big.rgba[60..64], &[12, 13, 14, 15]);
    }

    #[test]
    fn sized_crop_rejects_zero_and_wrong_sizes() {
        let image = || Image {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
        };
        assert!(crop_sized(image(), "x.png", 0, 2).is_none());
        assert!(crop_sized(image(), "x.png", 2, 2).is_some());
        assert!(crop_sized(image(), "x.png", 3, 2).is_none());
    }

    #[test]
    fn animation_strips_keep_the_first_frame_only() {
        let spec = MobTextureSpec {
            path: "x.png",
            width: 2,
            height: 2,
        };
        let strip = Image {
            width: 2,
            height: 6,
            rgba: (0..48).collect(),
        };
        let frame = crop_frame(strip, &spec).unwrap();
        assert_eq!((frame.width, frame.height, frame.rgba.len()), (2, 2, 16));
        assert_eq!(frame.rgba[15], 15);
        let wrong = Image {
            width: 3,
            height: 2,
            rgba: vec![0; 24],
        };
        assert!(crop_frame(wrong, &spec).is_none());
    }

    #[test]
    fn fire_strip_supports_arbitrary_frame_counts_and_hd_resolutions() {
        // 16 frames of 64x64 (64x1024), each frame tagged with its index in the red channel.
        let src_w = 64usize;
        let frames = 16usize;
        let mut rgba = Vec::with_capacity(src_w * src_w * frames * 4);
        for f in 0..frames {
            for _ in 0..src_w * src_w {
                rgba.extend_from_slice(&[(f * 10) as u8, 128, 64, 255]);
            }
        }
        let strip = Image {
            width: src_w as u32,
            height: (src_w * frames) as u32,
            rgba,
        };
        let fitted = fit_fire_strip(strip.clone(), None, "fire_layer_0.png", 16, 512).unwrap();
        assert_eq!((fitted.width, fitted.height), (16, 512));
        assert_eq!(fitted.rgba.len(), 16 * 512 * 4);
        // Slot 0 -> frame 0, slot 15 -> frame 15, slot 16 wraps to frame 0.
        assert_eq!(fitted.rgba[0], 0);
        assert_eq!(fitted.rgba[15 * 16 * 16 * 4], 150);
        assert_eq!(fitted.rgba[16 * 16 * 16 * 4], 0);

        // Respects .mcmeta frame order (e.g. rotated by 8 frames).
        let mcmeta = br#"{"animation":{"frames":[8,9,10,11,12,13,14,15,0,1,2,3,4,5,6,7]}}"#;
        let rotated = fit_fire_strip(strip, Some(mcmeta), "fire_layer_0.png", 16, 512).unwrap();
        assert_eq!(rotated.rgba[0], 80);
        assert_eq!(rotated.rgba[8 * 16 * 16 * 4], 0);

        // Static 1-frame fire texture (16x16) fills all 32 slots.
        let single = Image {
            width: 16,
            height: 16,
            rgba: vec![200u8; 16 * 16 * 4],
        };
        let tiled = fit_fire_strip(single, None, "fire_layer_1.png", 16, 512).unwrap();
        assert_eq!((tiled.width, tiled.height), (16, 512));
        assert_eq!(tiled.rgba[31 * 16 * 16 * 4], 200);

        // Non-multiple height is rejected.
        let bad = Image {
            width: 16,
            height: 24,
            rgba: vec![0; 16 * 24 * 4],
        };
        assert!(fit_fire_strip(bad, None, "fire_layer_0.png", 16, 512).is_none());
    }
}
