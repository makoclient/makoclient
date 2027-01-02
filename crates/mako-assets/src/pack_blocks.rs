use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::{BakedQuad, Blockstate, ModelJsonCache, VersionJar, bake_cached};

const STATES: &str = "assets/minecraft/blockstates/";
const OWN_BLOCK: &str = "assets/minecraft/textures/blocks/stone.png";
const NEW_FOLDER: &str = "block/";

#[derive(Debug, Default)]
pub(crate) struct PackBlocks {
    pub textures: BTreeSet<String>,
    pub renamed: Vec<(String, String)>,
}

impl VersionJar {
    /// A blockstate file with the variants of every pack laid over the game's, key by key, as the
    /// 1.8.9 client reads it.
    pub fn blockstate(&mut self, path: &str) -> Option<Vec<u8>> {
        let mut layers = self.read_layers(path).ok()?.into_iter();
        let first = layers.next()?;
        if layers.as_slice().is_empty() {
            return Some(first);
        }
        let mut merged: Value = crate::loose_json::read(&first).ok()?;
        for layer in layers {
            let Ok(Value::Object(mut layer)) = crate::loose_json::read(&layer) else {
                continue;
            };
            if let Some(Value::Object(over)) = layer.remove("variants")
                && let Some(variants) = merged.get_mut("variants").and_then(Value::as_object_mut)
            {
                variants.extend(over);
            }
        }
        serde_json::to_vec(&merged).ok()
    }

    /// The `textures/block` pictures that the game's own blockstates reach through the models of
    /// the packs, and the `textures/blocks` names whose faces those models draw with them.
    pub(crate) fn pack_blocks(&mut self) -> PackBlocks {
        let mut found = PackBlocks::default();
        if self.packs.is_empty() || self.read_base(OWN_BLOCK).is_err() {
            return found;
        }
        let mut votes: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
        let mut own_cache = ModelJsonCache::default();
        let mut cache = ModelJsonCache::default();
        for path in self.names_matching(|n| n.starts_with(STATES) && n.ends_with(".json")) {
            let Ok(own_bytes) = self.read_base(&path) else {
                continue;
            };
            let Ok(json) = serde_json::from_slice::<Value>(&own_bytes) else {
                continue;
            };
            let Some(keys) = json.get("variants").and_then(Value::as_object) else {
                continue;
            };
            let Some(own_state) = Blockstate::parse(&own_bytes) else {
                continue;
            };
            let Some(state) = self.blockstate(&path).and_then(|b| Blockstate::parse(&b)) else {
                continue;
            };
            for key in keys.keys() {
                let (Some(own_variant), Some(variant)) =
                    (own_state.variant(key), state.variant(key))
                else {
                    continue;
                };
                let Some(new) = bake_cached(&mut |p| self.read(p).ok(), variant, &mut cache) else {
                    continue;
                };
                found.textures.extend(
                    new.quads
                        .iter()
                        .map(|quad| &quad.texture)
                        .chain(&new.particle)
                        .filter(|texture| texture.starts_with(NEW_FOLDER))
                        .cloned(),
                );
                let Some(own) =
                    bake_cached(&mut |p| self.read_base(p).ok(), own_variant, &mut own_cache)
                else {
                    continue;
                };
                for (at, old) in own.quads.iter().enumerate() {
                    let same = |quad: &&BakedQuad| {
                        quad.normal == old.normal && quad.positions == old.positions
                    };
                    let nth = own.quads[..at].iter().filter(same).count();
                    if let Some(quad) = new.quads.iter().filter(same).nth(nth)
                        && quad.texture.starts_with(NEW_FOLDER)
                        && !old.texture.starts_with(NEW_FOLDER)
                    {
                        *votes
                            .entry(old.texture.clone())
                            .or_default()
                            .entry(quad.texture.clone())
                            .or_default() += 1;
                    }
                }
            }
        }
        for (old, new) in votes {
            let animation = format!("assets/minecraft/textures/blocks/{old}.png.mcmeta");
            if self.read(&animation).is_ok() {
                continue;
            }
            if let Some((new, _)) = new.into_iter().max_by_key(|(_, count)| *count) {
                found.renamed.push((old, new));
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use super::*;
    use crate::{BlockAtlas, Image, MinecraftDir, ResourcePack, encode_png};

    const GAME: [u8; 3] = [10, 20, 30];
    const PACK: [u8; 3] = [200, 100, 50];

    fn picture(colour: [u8; 3]) -> Vec<u8> {
        let [r, g, b] = colour;
        encode_png(&Image {
            width: 16,
            height: 16,
            rgba: [r, g, b, 255].repeat(256),
        })
        .unwrap()
    }

    fn colour(atlas: &BlockAtlas, name: &str) -> [u8; 3] {
        let edge = atlas.image.width as f32;
        let uv = atlas.tiles[name];
        let at = ((uv.v0 * edge) as u32 * atlas.image.width + (uv.u0 * edge) as u32) as usize * 4;
        atlas.image.rgba[at..at + 3].try_into().unwrap()
    }

    fn game_and_pack(
        temp: &crate::tests::TempDir,
        own: &[(&str, Vec<u8>)],
        files: &[(&str, Vec<u8>)],
    ) -> VersionJar {
        crate::tests::write_jar(&temp.0, "test", own);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("pack.mcmeta", options).unwrap();
        zip.write_all(br#"{"pack":{"pack_format":1,"description":"test"}}"#)
            .unwrap();
        for (path, bytes) in files {
            zip.start_file(*path, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let zip = zip.finish().unwrap().into_inner();
        let pack = ResourcePack::from_zip("Mine".into(), zip).unwrap();
        MinecraftDir::at(&temp.0)
            .version("test")
            .unwrap()
            .with_packs(vec![pack])
    }

    #[test]
    fn block_models_of_a_newer_pack_draw_its_pictures() {
        let temp = crate::tests::TempDir::new();
        let json = |text: &str| text.as_bytes().to_vec();
        let cube = |texture: &str| {
            let faces = ["up", "down", "north", "south", "east", "west"]
                .map(|face| format!(r##""{face}":{{"texture":"#all"}}"##))
                .join(",");
            json(&format!(
                r#"{{"textures":{{"all":"{texture}"}},"elements":[{{"from":[0,0,0],"to":[16,16,16],"faces":{{{faces}}}}}]}}"#
            ))
        };
        let state = |key: &str, model: &str| {
            json(&format!(
                r#"{{"variants":{{"{key}":{{"model":"{model}"}}}}}}"#
            ))
        };
        let own = [
            (OWN_BLOCK, picture(GAME)),
            (
                "assets/minecraft/textures/blocks/planks_oak.png",
                picture(GAME),
            ),
            (
                "assets/minecraft/blockstates/oak_planks.json",
                state("normal", "oak_planks"),
            ),
            (
                "assets/minecraft/models/block/oak_planks.json",
                cube("blocks/planks_oak"),
            ),
        ];
        let files = [
            (
                "assets/minecraft/blockstates/oak_planks.json",
                state("", "minecraft:block/oak_planks"),
            ),
            (
                "assets/minecraft/models/block/oak_planks.json",
                cube("minecraft:block/oak_planks"),
            ),
            (
                "assets/minecraft/textures/block/oak_planks.png",
                picture(PACK),
            ),
        ];
        let mut jar = game_and_pack(&temp, &own, &files);
        let merged = jar
            .blockstate("assets/minecraft/blockstates/oak_planks.json")
            .unwrap();
        let merged = Blockstate::parse(&merged).unwrap();
        assert_eq!(merged.variant("normal").unwrap().model, "oak_planks");
        let decoded = jar.decode_block_textures().unwrap();
        let blocks = jar.block_atlas_from(&decoded).unwrap();
        assert_eq!(colour(&blocks, "planks_oak"), PACK);
        assert_eq!(colour(&blocks, "block/oak_planks"), PACK);
        assert_eq!(colour(&blocks, "stone"), GAME);
        let variant = merged.variant("normal").unwrap();
        let model = bake_cached(
            &mut |path| jar.read(path).ok(),
            variant,
            &mut ModelJsonCache::default(),
        )
        .unwrap();
        assert!(
            model
                .quads
                .iter()
                .all(|quad| quad.texture == "block/oak_planks")
        );
    }
}
