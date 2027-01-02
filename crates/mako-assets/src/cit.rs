use std::collections::HashMap;

use rustc_hash::FxHashMap;

use crate::{
    ARMOUR_HEIGHT, ARMOUR_TEXTURES, ARMOUR_WIDTH, Image, VersionJar, decode_png, fit_texture,
};

/// Total 64x32 slots in the entity sheet's armour band (2048x64: 32 columns x 2 rows).
/// Slots `0..ARMOUR_TEXTURES` hold the 12 vanilla layers; slots `ARMOUR_TEXTURES..MAX_ARMOUR_TEXTURES`
/// hold deduplicated CIT armour overrides with no extra GPU memory.
pub const MAX_ARMOUR_TEXTURES: usize = 64;

const CIT_ROOTS: [&str; 2] = [
    "assets/minecraft/optifine/cit/",
    "assets/minecraft/mcpatcher/cit/",
];

const UNSUPPORTED_KEYS: [&str; 5] = [
    "enchantmentids",
    "enchantmentlevels",
    "stacksize",
    "hand",
    "components",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageRange {
    pub min: i16,
    pub max: i16,
}

impl DamageRange {
    #[inline]
    pub fn contains(self, damage: i16) -> bool {
        damage >= self.min && damage <= self.max
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitArmourRule {
    pub mask: Option<i16>,
    pub ranges: Vec<DamageRange>,
    pub slot: u8,
    pub layer: u8,
}

/// Precompiled CIT armour texture rules from active resource packs, keyed by 1.8.9 item ID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CitArmour {
    rules: FxHashMap<u16, Vec<CitArmourRule>>,
}

impl CitArmour {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Returns the armour-sheet texture slot (`ARMOUR_TEXTURES..MAX_ARMOUR_TEXTURES`) for an item
    /// at the given armour `layer` (`0` for `_layer_1`, `1` for `_layer_2`) and `damage`, if any
    /// CIT rule matches.
    #[inline]
    pub fn slot(&self, item: u16, layer: u8, damage: i16) -> Option<u8> {
        if self.rules.is_empty() {
            return None;
        }
        let rules = self.rules.get(&item)?;
        for rule in rules {
            if rule.layer != layer {
                continue;
            }
            let value = match rule.mask {
                Some(mask) => damage & mask,
                None => damage,
            };
            if rule.ranges.is_empty() || rule.ranges.iter().any(|r| r.contains(value)) {
                return Some(rule.slot);
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CitIconRule {
    pub mask: Option<i16>,
    pub ranges: Vec<DamageRange>,
    pub icon: [f32; 3],
}

impl CitIconRule {
    #[inline]
    pub fn matches(&self, damage: i16) -> bool {
        let value = match self.mask {
            Some(mask) => damage & mask,
            None => damage,
        };
        self.ranges.is_empty() || self.ranges.iter().any(|r| r.contains(value))
    }
}

/// Precompiled CIT item icon rules from active resource packs, keyed by 1.8.9 item ID.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CitIcons {
    rules: FxHashMap<u16, Vec<CitIconRule>>,
}

impl CitIcons {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Returns the packed GUI atlas icon rectangle `[x, y, size]` for an item and `damage`, if
    /// any CIT rule matches.
    #[inline]
    pub fn icon(&self, item: u16, damage: i16) -> Option<[f32; 3]> {
        if self.rules.is_empty() {
            return None;
        }
        let rules = self.rules.get(&item)?;
        rules
            .iter()
            .find(|rule| rule.matches(damage))
            .map(|rule| rule.icon)
    }

    /// Every rule with the 1.8.9 item ID it is for.
    pub fn rules(&self) -> impl Iterator<Item = (u16, &CitIconRule)> {
        self.rules
            .iter()
            .flat_map(|(&item, rules)| rules.iter().map(move |rule| (item, rule)))
    }
}

/// The first matching rule of an item wins, so they come in order of priority.
impl FromIterator<(u16, CitIconRule)> for CitIcons {
    fn from_iter<I: IntoIterator<Item = (u16, CitIconRule)>>(rules: I) -> Self {
        let mut by_item: FxHashMap<u16, Vec<CitIconRule>> = FxHashMap::default();
        for (item, rule) in rules {
            by_item.entry(item).or_default().push(rule);
        }
        Self { rules: by_item }
    }
}

/// Pending item icon CIT rules collected before `pack_icons` assigns atlas rects.
pub(crate) struct PendingCitIcons {
    pub(crate) textures: Vec<(String, Image)>,
    rules: Vec<(u16, Option<i16>, Vec<DamageRange>, String)>,
}

impl PendingCitIcons {
    pub(crate) fn finish(self, placed: &HashMap<String, [f32; 3]>) -> CitIcons {
        self.rules
            .into_iter()
            .filter_map(|(item, mask, ranges, key)| {
                let icon = *placed.get(&key)?;
                Some((item, CitIconRule { mask, ranges, icon }))
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CitKind {
    Item,
    Armour,
}

#[derive(Debug, Clone)]
struct ParsedRule {
    kind: CitKind,
    items: Vec<u16>,
    damage_spec: Option<String>,
    mask: Option<i16>,
    weight: i32,
    item_texture: Option<String>,
    armour_textures: Vec<(u8, String)>,
}

fn parse_properties(text: &str, prop_path: &str) -> Option<ParsedRule> {
    let mut kind = CitKind::Item;
    let mut items = Vec::new();
    let mut damage_spec = None;
    let mut mask = None;
    let mut weight = 0i32;
    let mut item_texture = None;
    let mut armour_textures = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((raw_key, raw_val)) = split_kv(line) else {
            continue;
        };
        let key = raw_key.trim();
        let val = raw_val.trim();
        let lower = key.to_ascii_lowercase();

        if lower.starts_with("nbt.") || UNSUPPORTED_KEYS.contains(&lower.as_str()) {
            return None;
        }

        match lower.as_str() {
            "type" => {
                kind = match val.to_ascii_lowercase().as_str() {
                    "item" => CitKind::Item,
                    "armor" | "armour" => CitKind::Armour,
                    _ => return None,
                };
            }
            "items" | "matchitems" => {
                for token in val.split_whitespace() {
                    if let Some(id) = parse_item_id(token)
                        && !items.contains(&id)
                    {
                        items.push(id);
                    }
                }
            }
            "damage" => {
                if !val.is_empty() {
                    damage_spec = Some(val.to_string());
                }
            }
            "damagemask" => {
                mask = parse_mask(val);
            }
            "weight" => {
                if let Ok(w) = val.parse::<i32>() {
                    weight = w;
                }
            }
            "texture" | "tile" => {
                if !val.is_empty() {
                    item_texture = Some(resolve_texture_path(prop_path, val));
                }
            }
            _ => {
                if let Some(rest) = lower
                    .strip_prefix("texture.")
                    .or_else(|| lower.strip_prefix("tile."))
                    && let Some(layer) = armour_layer_from_key(rest)
                    && !val.is_empty()
                {
                    let resolved = resolve_texture_path(prop_path, val);
                    if !armour_textures.iter().any(|(l, _)| *l == layer) {
                        armour_textures.push((layer, resolved));
                    }
                }
            }
        }
    }

    if items.is_empty() {
        return None;
    }

    match kind {
        CitKind::Item => {
            if item_texture.is_none() {
                // OptiFine default: `<stem>.png` beside the `.properties` file.
                let stem = prop_path.strip_suffix(".properties")?;
                item_texture = Some(format!("{stem}.png"));
            }
        }
        CitKind::Armour => {
            if armour_textures.is_empty() {
                return None;
            }
        }
    }

    Some(ParsedRule {
        kind,
        items,
        damage_spec,
        mask,
        weight,
        item_texture,
        armour_textures,
    })
}

fn split_kv(line: &str) -> Option<(&str, &str)> {
    let eq = line.find('=');
    let colon = line.find(':');
    let at = match (eq, colon) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    Some((&line[..at], &line[at + 1..]))
}

fn parse_mask(raw: &str) -> Option<i16> {
    let s = raw.trim();
    let parsed = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u16::from_str_radix(hex, 16).ok()?
    } else {
        s.parse::<u16>().ok()?
    };
    Some(parsed as i16)
}

fn armour_layer_from_key(rest: &str) -> Option<u8> {
    let name = rest.rsplit('/').next().unwrap_or(rest);
    let name = name.strip_suffix(".png").unwrap_or(name);
    if name.ends_with("_layer_1") {
        Some(0)
    } else if name.ends_with("_layer_2") {
        Some(1)
    } else {
        None
    }
}

fn resolve_texture_path(prop_path: &str, raw: &str) -> String {
    let trimmed = raw.trim().replace('\\', "/");
    let with_ext = if trimmed.ends_with(".png") {
        trimmed
    } else {
        format!("{trimmed}.png")
    };
    if with_ext.starts_with("assets/") {
        return with_ext;
    }
    if let Some(rel) = with_ext.strip_prefix('/') {
        return format!("assets/minecraft/{rel}");
    }
    if let Some(rel) = with_ext.strip_prefix("~/") {
        let base = if prop_path.starts_with("assets/minecraft/optifine/") {
            "assets/minecraft/optifine/"
        } else {
            "assets/minecraft/mcpatcher/"
        };
        return format!("{base}{rel}");
    }
    let dir = prop_path.rsplit_once('/').map_or("", |(parent, _)| parent);
    if dir.is_empty() {
        with_ext
    } else {
        format!("{dir}/{with_ext}")
    }
}

/// Parses an OptiFine CIT `damage` specification for a given item ID into precomputed inclusive
/// integer ranges.
fn parse_damage_ranges(spec: &str, item: u16) -> Option<Vec<DamageRange>> {
    let max_dmg = item_max_damage(item);
    let mut ranges = Vec::new();
    for token in spec.split_whitespace() {
        let range = if let Some((lo_s, hi_s)) = split_range_dash(token) {
            let min = if lo_s.is_empty() {
                0
            } else {
                parse_bound(lo_s, max_dmg, false)?
            };
            let max = if hi_s.is_empty() {
                i16::MAX
            } else {
                parse_bound(hi_s, max_dmg, true)?
            };
            DamageRange {
                min: min.min(max),
                max: min.max(max),
            }
        } else {
            let min = parse_bound(token, max_dmg, false)?;
            let max = parse_bound(token, max_dmg, true)?;
            DamageRange { min, max }
        };
        ranges.push(range);
    }
    (!ranges.is_empty()).then_some(ranges)
}

fn split_range_dash(token: &str) -> Option<(&str, &str)> {
    // Handles `20%-50%`, `50%-`, `-50%`, `100-200`, while avoiding splitting a leading `-` of a
    // single negative number (damage values in CIT are non-negative, so `-50` means `0..=50`).
    let pos = token.find('-')?;
    Some((&token[..pos], &token[pos + 1..]))
}

fn parse_bound(token: &str, max_dmg: u16, upper: bool) -> Option<i16> {
    if let Some(pct_str) = token.strip_suffix('%') {
        if max_dmg == 0 {
            return None;
        }
        let pct = pct_str.parse::<u32>().ok()?;
        let max_u32 = u32::from(max_dmg);
        if upper {
            if pct >= 100 {
                return Some(i16::MAX);
            }
            let raw = ((pct + 1) * max_u32).saturating_sub(1) / 100;
            Some(raw.min(i16::MAX as u32) as i16)
        } else {
            if pct == 0 {
                return Some(0);
            }
            let raw = (pct * max_u32).div_ceil(100);
            Some(raw.min(i16::MAX as u32) as i16)
        }
    } else {
        let value = token.parse::<i32>().ok()?;
        Some(value.clamp(0, i32::from(i16::MAX)) as i16)
    }
}

/// 1.8.9 max durability for damageable items (matches vanilla 1.8.9 / `mako_world::item_data::max_damage`).
fn item_max_damage(id: u16) -> u16 {
    match id {
        268..=271 | 290 => 59,
        272..=275 | 291 => 131,
        256..=258 | 267 | 292 => 250,
        276..=279 | 293 => 1561,
        283..=286 | 294 => 32,
        259 | 346 => 64,
        261 => 384,
        359 => 238,
        398 => 25,
        298 => 55,
        299 => 80,
        300 => 75,
        301 => 65,
        302 | 306 => 165,
        303 | 307 => 240,
        304 | 308 => 225,
        305 | 309 => 195,
        310 => 363,
        311 => 528,
        312 => 495,
        313 => 429,
        314 => 77,
        315 => 112,
        316 => 105,
        317 => 91,
        _ => 0,
    }
}

fn parse_item_id(token: &str) -> Option<u16> {
    if let Ok(id) = token.parse::<u16>() {
        return Some(id);
    }
    let name = token.strip_prefix("minecraft:").unwrap_or(token);
    let lower = name.to_ascii_lowercase();
    let id = match lower.as_str() {
        "iron_shovel" => 256,
        "iron_pickaxe" => 257,
        "iron_axe" => 258,
        "flint_and_steel" => 259,
        "bow" => 261,
        "iron_sword" => 267,
        "wooden_sword" => 268,
        "wooden_shovel" => 269,
        "wooden_pickaxe" => 270,
        "wooden_axe" => 271,
        "stone_sword" => 272,
        "stone_shovel" => 273,
        "stone_pickaxe" => 274,
        "stone_axe" => 275,
        "diamond_sword" => 276,
        "diamond_shovel" => 277,
        "diamond_pickaxe" => 278,
        "diamond_axe" => 279,
        "golden_sword" => 283,
        "golden_shovel" => 284,
        "golden_pickaxe" => 285,
        "golden_axe" => 286,
        "wooden_hoe" => 290,
        "stone_hoe" => 291,
        "iron_hoe" => 292,
        "diamond_hoe" => 293,
        "golden_hoe" => 294,
        "leather_helmet" => 298,
        "leather_chestplate" => 299,
        "leather_leggings" => 300,
        "leather_boots" => 301,
        "chainmail_helmet" => 302,
        "chainmail_chestplate" => 303,
        "chainmail_leggings" => 304,
        "chainmail_boots" => 305,
        "iron_helmet" => 306,
        "iron_chestplate" => 307,
        "iron_leggings" => 308,
        "iron_boots" => 309,
        "diamond_helmet" => 310,
        "diamond_chestplate" => 311,
        "diamond_leggings" => 312,
        "diamond_boots" => 313,
        "golden_helmet" => 314,
        "golden_chestplate" => 315,
        "golden_leggings" => 316,
        "golden_boots" => 317,
        "fishing_rod" => 346,
        "shears" => 359,
        "carrot_on_a_stick" => 398,
        _ => return None,
    };
    Some(id)
}

/// Collects parsed CIT rules from all active resource packs in priority order (topmost pack first,
/// `optifine/cit` before `mcpatcher/cit`, highest `weight` first, alphabetical path on ties).
fn collect_rules(jar: &VersionJar, want: CitKind) -> Vec<(usize, ParsedRule)> {
    let mut collected = Vec::new();
    for (pack_idx, pack) in jar.packs.iter().enumerate().rev() {
        let mut pack_entries: Vec<(usize, String, ParsedRule)> = Vec::new();
        for name in pack.names() {
            if !name.ends_with(".properties") {
                continue;
            }
            let Some(root_rank) = CIT_ROOTS.iter().position(|root| name.starts_with(root)) else {
                continue;
            };
            let Ok(bytes) = pack.read(name) else {
                continue;
            };
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            if let Some(rule) = parse_properties(text, name)
                && rule.kind == want
            {
                pack_entries.push((root_rank, name.to_string(), rule));
            }
        }
        pack_entries.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.2.weight.cmp(&a.2.weight))
                .then_with(|| a.1.cmp(&b.1))
        });
        for (_, _, rule) in pack_entries {
            collected.push((pack_idx, rule));
        }
    }
    collected
}

/// Loads CIT armour textures into slots `ARMOUR_TEXTURES..MAX_ARMOUR_TEXTURES` (deduplicated per
/// pack and PNG path) and returns the extra texture images plus the compiled lookup table.
pub(crate) fn load_cit_armour(jar: &VersionJar) -> (Vec<Option<Image>>, CitArmour) {
    if jar.packs.is_empty() {
        return (Vec::new(), CitArmour::default());
    }
    let parsed = collect_rules(jar, CitKind::Armour);
    if parsed.is_empty() {
        return (Vec::new(), CitArmour::default());
    }

    let mut extra_textures: Vec<Option<Image>> = Vec::new();
    let mut slot_cache: FxHashMap<(usize, String), u8> = FxHashMap::default();
    let mut by_item: FxHashMap<u16, Vec<CitArmourRule>> = FxHashMap::default();

    for (pack_idx, rule) in parsed {
        let pack = &jar.packs[pack_idx];
        for (layer, tex_path) in &rule.armour_textures {
            let cache_key = (pack_idx, tex_path.clone());
            let slot = if let Some(&existing) = slot_cache.get(&cache_key) {
                existing
            } else {
                let next_slot = ARMOUR_TEXTURES + extra_textures.len();
                if next_slot >= MAX_ARMOUR_TEXTURES {
                    log::warn!("CIT armour texture limit ({MAX_ARMOUR_TEXTURES}) reached");
                    continue;
                }
                let image = match pack
                    .read(tex_path)
                    .and_then(|bytes| decode_png(&bytes))
                    .ok()
                    .and_then(|img| fit_texture(img, ARMOUR_WIDTH, ARMOUR_HEIGHT))
                {
                    Some(img) => img,
                    None => {
                        log::warn!("skipping CIT armour texture {tex_path}");
                        continue;
                    }
                };
                let slot = next_slot as u8;
                extra_textures.push(Some(image));
                slot_cache.insert(cache_key, slot);
                slot
            };

            for &item in &rule.items {
                let ranges = match &rule.damage_spec {
                    Some(spec) => match parse_damage_ranges(spec, item) {
                        Some(r) => r,
                        None => continue,
                    },
                    None => Vec::new(),
                };
                by_item.entry(item).or_default().push(CitArmourRule {
                    mask: rule.mask,
                    ranges,
                    slot,
                    layer: *layer,
                });
            }
        }
    }

    (extra_textures, CitArmour { rules: by_item })
}

/// Loads CIT item icon textures (deduplicated per pack and PNG path) ready to be packed into the
/// GUI atlas alongside standard item icons.
pub(crate) fn load_cit_icons(jar: &VersionJar) -> PendingCitIcons {
    if jar.packs.is_empty() {
        return PendingCitIcons {
            textures: Vec::new(),
            rules: Vec::new(),
        };
    }
    let parsed = collect_rules(jar, CitKind::Item);
    if parsed.is_empty() {
        return PendingCitIcons {
            textures: Vec::new(),
            rules: Vec::new(),
        };
    }

    let mut textures: Vec<(String, Image)> = Vec::new();
    let mut key_cache: FxHashMap<(usize, String), String> = FxHashMap::default();
    let mut rules: Vec<(u16, Option<i16>, Vec<DamageRange>, String)> = Vec::new();

    for (pack_idx, rule) in parsed {
        let Some(tex_path) = &rule.item_texture else {
            continue;
        };
        let cache_key = (pack_idx, tex_path.clone());
        let key = if let Some(existing) = key_cache.get(&cache_key) {
            existing.clone()
        } else {
            let pack = &jar.packs[pack_idx];
            let Ok(image) = pack.read(tex_path).and_then(|bytes| decode_png(&bytes)) else {
                log::warn!("skipping CIT item texture {tex_path}");
                continue;
            };
            if image.width == 0
                || image.height < image.width
                || !image.height.is_multiple_of(image.width)
                || image.rgba.len() != image.width as usize * image.height as usize * 4
            {
                log::warn!("skipping CIT item texture {tex_path}: unsupported dimensions");
                continue;
            }
            // Keep first square frame if animated strip.
            let frame_bytes = image.width as usize * image.width as usize * 4;
            let mut rgba = image.rgba;
            rgba.truncate(frame_bytes);
            let square = Image {
                width: image.width,
                height: image.width,
                rgba,
            };
            let key = format!("items/cit/{}", textures.len());
            textures.push((key.clone(), square));
            key_cache.insert(cache_key, key.clone());
            key
        };

        for &item in &rule.items {
            let ranges = match &rule.damage_spec {
                Some(spec) => match parse_damage_ranges(spec, item) {
                    Some(r) => r,
                    None => continue,
                },
                None => Vec::new(),
            };
            rules.push((item, rule.mask, ranges, key.clone()));
        }
    }

    PendingCitIcons { textures, rules }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentage_damage_ranges_cover_contiguous_tiers_without_gaps() {
        // Diamond helmet max_damage = 363.
        let green = parse_damage_ranges("20%-50%", 310).unwrap();
        let yellow = parse_damage_ranges("51%-85%", 310).unwrap();
        let critical = parse_damage_ranges("85%-100%", 310).unwrap();

        assert_eq!(green[0].min, 73);
        assert_eq!(green[0].max, 185);
        assert_eq!(yellow[0].min, 186);
        assert_eq!(yellow[0].max, 312);
        assert_eq!(critical[0].min, 309);
        assert_eq!(critical[0].max, i16::MAX);

        // No gap between 50% (185) and 51% (186).
        assert_eq!(green[0].max + 1, yellow[0].min);
        assert!(!green[0].contains(0));
        assert!(!green[0].contains(72));
        assert!(green[0].contains(73));
        assert!(yellow[0].contains(200));
        assert!(critical[0].contains(363));
    }

    #[test]
    fn properties_parser_handles_armor_and_item_and_skips_nbt_rules() {
        let armour = parse_properties(
            "type=armor\r\nitems=310\r\ntexture.diamond_layer_1=armor_layer1\r\ndamage=51%-85%\r\n",
            "assets/minecraft/mcpatcher/cit/durability/yellow/helmet.properties",
        )
        .unwrap();
        assert_eq!(armour.kind, CitKind::Armour);
        assert_eq!(armour.items, vec![310]);
        assert_eq!(
            armour.armour_textures,
            vec![(
                0,
                "assets/minecraft/mcpatcher/cit/durability/yellow/armor_layer1.png".to_string()
            )]
        );

        let icon = parse_properties(
            "type=item\nitems=minecraft:diamond_leggings\ntexture=diamond_leggings\ndamage=85%-100%\n",
            "assets/minecraft/mcpatcher/cit/durability/critical/leggings_icon.properties",
        )
        .unwrap();
        assert_eq!(icon.kind, CitKind::Item);
        assert_eq!(icon.items, vec![312]);
        assert_eq!(
            icon.item_texture.as_deref(),
            Some("assets/minecraft/mcpatcher/cit/durability/critical/diamond_leggings.png")
        );

        // Unsupported enchantment/NBT matchers must be skipped rather than matching everything.
        assert!(
            parse_properties(
                "type=item\nitems=403\ntexture=book\nenchantmentIDs=16\n",
                "assets/minecraft/mcpatcher/cit/books/sharp.properties",
            )
            .is_none()
        );
        assert!(
            parse_properties(
                "type=item\nitems=276\ntexture=custom\nnbt.display.Name=Excalibur\n",
                "assets/minecraft/mcpatcher/cit/sword.properties",
            )
            .is_none()
        );
    }

    #[test]
    fn cit_armour_and_icon_lookups_match_layer_and_damage() {
        let armour = CitArmour {
            rules: [(
                310,
                vec![
                    CitArmourRule {
                        mask: None,
                        ranges: vec![DamageRange { min: 73, max: 185 }],
                        slot: 12,
                        layer: 0,
                    },
                    CitArmourRule {
                        mask: None,
                        ranges: vec![DamageRange { min: 186, max: 312 }],
                        slot: 13,
                        layer: 0,
                    },
                ],
            )]
            .into_iter()
            .collect(),
        };
        assert_eq!(armour.slot(310, 0, 0), None);
        assert_eq!(armour.slot(310, 0, 100), Some(12));
        assert_eq!(armour.slot(310, 1, 100), None);
        assert_eq!(armour.slot(310, 0, 250), Some(13));

        let icons = CitIcons {
            rules: [(
                310,
                vec![CitIconRule {
                    mask: None,
                    ranges: vec![DamageRange { min: 186, max: 312 }],
                    icon: [10.0, 20.0, 32.0],
                }],
            )]
            .into_iter()
            .collect(),
        };
        assert_eq!(icons.icon(310, 100), None);
        assert_eq!(icons.icon(310, 250), Some([10.0, 20.0, 32.0]));
    }
}
