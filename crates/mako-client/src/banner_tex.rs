use std::collections::{HashMap, HashSet};

use mako_assets::{BANNER_CELL, BANNER_SLOTS, Image, TILE_BANNER_SLOTS, TileSheet};
use mako_protocol::nbt::{Nbt, read_root};
use mako_render::tile_mesh::{dye_color, pattern_file};
use mako_world::{BannerLook, ItemStack, Worn};

const MAX_LAYERS: usize = 16;
const BASE_MASK: &str = "base";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BannerSpec {
    base: u8,
    layers: Vec<(&'static str, u8)>,
}

impl BannerSpec {
    pub fn from_stack(stack: &ItemStack) -> Self {
        let nbt = stack
            .raw_tag
            .as_deref()
            .and_then(|mut raw| read_root(&mut raw).ok().flatten());
        let tag = nbt.as_ref().and_then(|nbt| nbt.get("BlockEntityTag"));
        let layers = tag
            .and_then(|tag| tag.get("Patterns"))
            .and_then(Nbt::as_list)
            .map(|list| {
                list.iter()
                    .filter_map(|entry| {
                        let file = pattern_file(entry.str("Pattern")?)?;
                        let color = u8::try_from(entry.int("Color")? & 15).ok()?;
                        Some((file, color))
                    })
                    .take(MAX_LAYERS)
                    .collect()
            })
            .unwrap_or_default();
        let base = tag
            .and_then(|tag| tag.int("Base"))
            .map_or((stack.damage & 15) as u8, |base| (base & 15) as u8);
        Self { base, layers }
    }

    pub fn from_worn(worn: &Worn) -> Self {
        worn.banner.as_ref().map_or_else(
            || Self::placed((worn.damage & 15) as u8, &[]),
            Self::from_look,
        )
    }

    pub fn placed(base: u8, patterns: &[(String, u8)]) -> Self {
        let layers = patterns
            .iter()
            .filter_map(|(code, color)| Some((pattern_file(code)?, color & 15)))
            .take(MAX_LAYERS)
            .collect();
        Self {
            base: base & 15,
            layers,
        }
    }

    fn from_look(look: &BannerLook) -> Self {
        let layers = (0..usize::from(look.count))
            .filter_map(|index| {
                let file = pattern_file(look.layer_code(index)?)?;
                Some((file, look.layer_color(index)))
            })
            .collect();
        Self {
            base: look.base,
            layers,
        }
    }

    pub fn key(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut feed = |byte: u8| {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100_0000_01b3);
        };
        feed(self.base);
        for (file, color) in &self.layers {
            file.bytes().for_each(&mut feed);
            feed(*color);
        }
        hash
    }

    pub fn compose(&self, sheet: &TileSheet) -> Option<Image> {
        let cell = BANNER_CELL as usize;
        let base = sheet.rect("banner_base")?;
        let mut out = vec![0u8; cell * cell * 4];
        let copy_rows = base.height.min(BANNER_CELL) as usize;
        let copy_cols = base.width.min(BANNER_CELL) as usize;
        for y in 0..copy_rows {
            for x in 0..copy_cols {
                let src =
                    (((base.y as usize + y) * sheet.image.width as usize) + base.x as usize + x)
                        * 4;
                let dst = (y * cell + x) * 4;
                out[dst..dst + 4].copy_from_slice(sheet.image.rgba.get(src..src + 4)?);
            }
        }
        let cloth = out.clone();
        let layers = std::iter::once((BASE_MASK, self.base)).chain(self.layers.iter().copied());
        for (file, color) in layers {
            let Some(mask) = sheet.rect(&format!("banner/{file}")) else {
                continue;
            };
            let dye = dye_color(color);
            for y in 0..mask.height.min(BANNER_CELL) as usize {
                for x in 0..mask.width.min(BANNER_CELL) as usize {
                    let src = (((mask.y as usize + y) * sheet.image.width as usize)
                        + mask.x as usize
                        + x)
                        * 4;
                    let Some(texel) = sheet.image.rgba.get(src..src + 4) else {
                        continue;
                    };
                    let dst = (y * cell + x) * 4;
                    paint_layer(&mut out[dst..dst + 4], &cloth[dst..dst + 4], texel, dye);
                }
            }
        }
        Some(Image {
            width: BANNER_CELL,
            height: BANNER_CELL,
            rgba: out,
        })
    }
}

fn paint_layer(out: &mut [u8], cloth: &[u8], mask: &[u8], dye: [f32; 3]) {
    let weight = f32::from(mask[0]) / 255.0 * f32::from(mask[3]) / 255.0;
    if weight <= 0.0 {
        return;
    }
    for c in 0..3 {
        let painted = f32::from(cloth[c]) * dye[c];
        let blended = f32::from(out[c]) * (1.0 - weight) + painted * weight;
        out[c] = blended.round().clamp(0.0, 255.0) as u8;
    }
    out[3] = out[3].max(mask[3]);
}

#[derive(Debug, Default)]
pub struct WorldBanners {
    ready: HashMap<u64, usize>,
    owners: Vec<Option<(u64, u64)>>,
    generation: u64,
}

impl WorldBanners {
    pub fn begin(&mut self) {
        self.generation += 1;
    }

    pub fn slot(&mut self, key: u64, upload: impl FnOnce(usize) -> bool) -> Option<usize> {
        if self.owners.is_empty() {
            self.owners = vec![None; TILE_BANNER_SLOTS];
        }
        let generation = self.generation;
        if let Some(&slot) = self.ready.get(&key) {
            self.owners[slot] = Some((key, generation));
            return Some(slot);
        }
        let slot = self
            .owners
            .iter()
            .position(|owner| owner.is_none_or(|(_, used)| used < generation))?;
        if let Some((old, _)) = self.owners[slot].take() {
            self.ready.remove(&old);
        }
        if !upload(slot) {
            return None;
        }
        self.ready.insert(key, slot);
        self.owners[slot] = Some((key, generation));
        Some(slot)
    }
}

#[derive(Debug, Default)]
pub struct BannerSlots {
    ready: HashMap<u64, usize>,
    owner: HashMap<usize, u64>,
    queued: HashSet<u64>,
    failed: HashSet<u64>,
    pending: Vec<(u64, BannerSpec)>,
    next: usize,
}

impl BannerSlots {
    pub fn lookup(&mut self, spec: &BannerSpec) -> Option<usize> {
        let key = spec.key();
        if let Some(slot) = self.ready.get(&key) {
            return Some(*slot);
        }
        if !self.failed.contains(&key) && self.queued.insert(key) {
            self.pending.push((key, spec.clone()));
        }
        None
    }

    pub fn take_pending(&mut self) -> Vec<(u64, BannerSpec)> {
        std::mem::take(&mut self.pending)
    }

    pub fn claim(&mut self, key: u64) -> usize {
        let slot = self.next % BANNER_SLOTS;
        self.next += 1;
        if let Some(old) = self.owner.remove(&slot) {
            self.ready.remove(&old);
        }
        self.owner.insert(slot, key);
        slot
    }

    pub fn finish(&mut self, key: u64, slot: usize, uploaded: bool) {
        self.queued.remove(&key);
        if uploaded {
            self.ready.insert(key, slot);
        } else {
            self.owner.remove(&slot);
            self.failed.insert(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_assets::SheetRect;
    use mako_protocol::nbt::write_root;

    fn tagged(patterns: &[(&str, i32)], base: Option<i32>) -> ItemStack {
        let entries: Vec<Nbt> = patterns
            .iter()
            .map(|(code, color)| {
                Nbt::Compound(vec![
                    ("Pattern".into(), Nbt::String((*code).into())),
                    ("Color".into(), Nbt::Int(*color)),
                ])
            })
            .collect();
        let mut tag = vec![("Patterns".to_string(), Nbt::List(entries))];
        if let Some(base) = base {
            tag.push(("Base".into(), Nbt::Int(base)));
        }
        let root = Nbt::Compound(vec![("BlockEntityTag".into(), Nbt::Compound(tag))]);
        let mut raw = Vec::new();
        write_root(&mut raw, Some(&root));
        let mut stack = ItemStack::new(425, 1, 4);
        stack.raw_tag = Some(raw.into());
        stack
    }

    #[test]
    fn plain_banners_take_their_colour_from_the_damage_value() {
        let stack = ItemStack::new(425, 1, 4);
        let plain = BannerSpec::from_stack(&stack);
        assert_eq!(plain, BannerSpec::placed(4, &[]));
        assert_eq!(BannerSpec::from_stack(&tagged(&[], None)), plain);
        assert_eq!(BannerSpec::from_worn(&Worn::from_stack(&stack)), plain);
    }

    #[test]
    fn spec_reads_patterns_and_the_base() {
        let spec = BannerSpec::from_stack(&tagged(&[("bs", 1), ("zz", 2), ("cr", 7)], Some(9)));
        assert_eq!(spec.base, 9);
        assert_eq!(spec.layers.len(), 2);
        let spec = BannerSpec::from_stack(&tagged(&[("bs", 1)], None));
        assert_eq!(spec.base, 4);
    }

    #[test]
    fn a_worn_banner_gives_the_same_spec_as_the_stack() {
        let stack = tagged(&[("bs", 1), ("zz", 2), ("cr", 7)], Some(9));
        let worn = Worn::from_stack(&stack);
        assert_eq!(BannerSpec::from_worn(&worn), BannerSpec::from_stack(&stack));
    }

    #[test]
    fn keys_differ_by_pattern_and_colour() {
        let a = BannerSpec::from_stack(&tagged(&[("bs", 1)], None));
        let b = BannerSpec::from_stack(&tagged(&[("bs", 2)], None));
        let c = BannerSpec::from_stack(&tagged(&[("ts", 1)], None));
        assert_ne!(a.key(), b.key());
        assert_ne!(a.key(), c.key());
        assert_eq!(a.key(), a.clone().key());
    }

    fn sheet() -> TileSheet {
        let mut image = Image {
            width: 8,
            height: 4,
            rgba: vec![0; 8 * 4 * 4],
        };
        for i in 0..4 * 4 {
            image.rgba[i * 4..i * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
        let mut rects = HashMap::new();
        rects.insert(
            "banner_base".to_string(),
            SheetRect {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            },
        );
        rects.insert(
            "banner/base".to_string(),
            SheetRect {
                x: 4,
                y: 0,
                width: 4,
                height: 4,
            },
        );
        for y in 0..4 {
            for x in 4..8 {
                let at = (y * 8 + x) * 4;
                image.rgba[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        TileSheet {
            image,
            rects,
            font_widths: [0; 128],
        }
    }

    fn byte(value: f32) -> u8 {
        (value * 255.0).round() as u8
    }

    #[test]
    fn compose_paints_the_base_colour_through_the_mask() {
        let spec = BannerSpec {
            base: 1,
            layers: vec![("nonexistent", 2)],
        };
        let out = spec.compose(&sheet()).expect("image");
        assert_eq!((out.width, out.height), (BANNER_CELL, BANNER_CELL));
        let [r, g, b] = dye_color(1);
        assert_eq!(out.rgba[0..4], [byte(r), byte(g), byte(b), 255]);
        let outside = (10 * BANNER_CELL as usize + 10) * 4;
        assert_eq!(out.rgba[outside + 3], 0);
    }

    #[test]
    fn layers_keep_the_cloth_shading_and_blend_by_mask_strength() {
        let cloth = [200, 100, 50, 255];
        let mut out = cloth;
        paint_layer(&mut out, &cloth, &[255, 255, 255, 255], [1.0, 0.5, 0.0]);
        assert_eq!(out, [200, 50, 0, 255]);
        let mut half = cloth;
        paint_layer(&mut half, &cloth, &[128, 128, 128, 255], [0.0, 0.0, 0.0]);
        assert_eq!(half, [100, 50, 25, 255]);
        let mut untouched = cloth;
        paint_layer(&mut untouched, &cloth, &[0, 0, 0, 255], [0.0; 3]);
        paint_layer(&mut untouched, &cloth, &[255, 255, 255, 0], [0.0; 3]);
        assert_eq!(untouched, cloth);
    }

    #[test]
    fn placed_banners_always_get_a_spec_and_drop_unknown_patterns() {
        let plain = BannerSpec::placed(14, &[]);
        assert_eq!((plain.base, plain.layers.len()), (14, 0));
        let patterns: Vec<(String, u8)> = (0..40)
            .map(|i| (if i % 2 == 0 { "bs" } else { "nope" }.to_string(), 17))
            .collect();
        let spec = BannerSpec::placed(31, &patterns);
        assert_eq!(spec.base, 15);
        assert_eq!(spec.layers.len(), MAX_LAYERS);
        assert!(
            spec.layers
                .iter()
                .all(|&(file, color)| file == "stripe_bottom" && color == 1)
        );
        assert_ne!(plain.key(), spec.key());
    }

    #[test]
    fn world_banner_slots_are_reused_and_recycled_between_builds() {
        let mut slots = WorldBanners::default();
        slots.begin();
        assert_eq!(slots.slot(1, |_| true), Some(0));
        assert_eq!(slots.slot(1, |_| panic!("already uploaded")), Some(0));
        assert_eq!(slots.slot(2, |_| false), None);
        assert_eq!(slots.slot(2, |_| true), Some(1));
        for key in 3..TILE_BANNER_SLOTS as u64 + 1 {
            assert!(slots.slot(key, |_| true).is_some());
        }
        assert_eq!(slots.slot(9999, |_| true), None);
        slots.begin();
        assert_eq!(slots.slot(2, |_| panic!("kept")), Some(1));
        let reused = slots.slot(9999, |_| true).unwrap();
        assert_ne!(reused, 1);
        assert_eq!(slots.slot(1, |_| true).map(|s| s != reused), Some(true));
    }
    #[test]
    fn slots_queue_once_and_recycle_round_robin() {
        let mut slots = BannerSlots::default();
        let spec = BannerSpec::from_stack(&tagged(&[("bs", 1)], None));
        assert!(slots.lookup(&spec).is_none());
        assert!(slots.lookup(&spec).is_none());
        let pending = slots.take_pending();
        assert_eq!(pending.len(), 1);
        let slot = slots.claim(pending[0].0);
        slots.finish(pending[0].0, slot, true);
        assert_eq!(slots.lookup(&spec), Some(slot));
        for i in 0..BANNER_SLOTS as u64 {
            let s = slots.claim(1000 + i);
            slots.finish(1000 + i, s, true);
        }
        assert!(slots.lookup(&spec).is_none());
    }

    #[test]
    fn failed_uploads_are_not_requeued() {
        let mut slots = BannerSlots::default();
        let spec = BannerSpec::from_stack(&tagged(&[("bs", 1)], None));
        slots.lookup(&spec);
        let key = slots.take_pending()[0].0;
        let slot = slots.claim(key);
        slots.finish(key, slot, false);
        assert!(slots.lookup(&spec).is_none());
        assert!(slots.take_pending().is_empty());
    }
}
