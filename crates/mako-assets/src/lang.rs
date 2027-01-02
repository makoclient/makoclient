use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use crate::{AssetStore, Error, Result, VersionJar, loose_json};

const MAX_META_BYTES: usize = 1024 * 1024;
const MAX_LANG_BYTES: usize = 1024 * 1024;
const MAX_JSON_LANG_BYTES: usize = 4 * 1024 * 1024;
const MAX_LANG_ENTRIES: usize = 65_536;
/// The most `%` signs a translation may have. The game's own have a handful; every one can stand
/// for a text of the server's, which a resource pack must not multiply without end.
const MAX_PLACES: usize = 256;
const MAX_LANGUAGES: usize = 1024;
const MAX_CODE_LEN: usize = 16;
const EN_US: &str = "en_US";
const PACK_META: &str = "pack.mcmeta";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageInfo {
    pub code: String,
    pub name: String,
    pub region: String,
    pub bidirectional: bool,
}

impl LanguageInfo {
    pub fn english() -> Self {
        Self {
            code: EN_US.to_string(),
            name: "English".to_string(),
            region: "US".to_string(),
            bidirectional: false,
        }
    }

    pub fn display(&self) -> String {
        format!("{} ({})", self.name, self.region)
    }
}

#[derive(Deserialize)]
struct PackMeta {
    #[serde(default)]
    language: Value,
}

#[derive(Deserialize)]
struct RawLanguage {
    name: Option<String>,
    #[serde(default)]
    region: String,
    #[serde(default)]
    bidirectional: bool,
}

pub fn languages(jar: &mut VersionJar, store: &AssetStore) -> Result<Vec<LanguageInfo>> {
    let mut map = HashMap::from([(EN_US.to_string(), LanguageInfo::english())]);
    match jar.read(PACK_META) {
        Ok(bytes) => merge_meta(&mut map, &bytes)?,
        Err(Error::MissingFile(_)) => {}
        Err(e) => return Err(e),
    }
    match store.read(PACK_META) {
        Ok(bytes) => merge_meta(&mut map, &bytes)?,
        Err(Error::MissingFile(_)) => {}
        Err(e) => return Err(e),
    }
    let mut list: Vec<LanguageInfo> = map.into_values().collect();
    list.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(list)
}

pub fn read_language(jar: &mut VersionJar, store: &AssetStore, code: &str) -> Result<Vec<u8>> {
    if !valid_code(code) {
        return Err(Error::MissingFile(format!("minecraft/lang/{code}.lang")));
    }
    let bytes = if code == EN_US {
        jar.read("assets/minecraft/lang/en_US.lang")?
    } else {
        store.read(&format!("minecraft/lang/{code}.lang"))?
    };
    if bytes.len() > MAX_LANG_BYTES {
        return Err(Error::UnsupportedImage(format!(
            "language {code} is too large"
        )));
    }
    Ok(bytes)
}

pub fn read_language_json(
    jar: &mut VersionJar,
    store: &AssetStore,
    code: &str,
) -> Result<HashMap<String, String>> {
    if !valid_code(code) {
        return Err(Error::MissingFile(format!("minecraft/lang/{code}.json")));
    }
    let lower = code.to_ascii_lowercase();
    // Every layer (the game's file, then each enabled pack, bottom to top) adds to the one below,
    // so a pack can change a few strings and keep the rest.
    let layers = if lower == "en_us" {
        jar.read_layers("assets/minecraft/lang/en_us.json")?
    } else {
        let mut layers = store.read_layers(&format!("minecraft/lang/{lower}.json"))?;
        if layers.is_empty() {
            layers = jar.read_layers(&format!("assets/minecraft/lang/{lower}.json"))?;
        }
        layers
    };
    let mut entries: HashMap<String, String> = HashMap::new();
    for (index, bytes) in layers.iter().enumerate() {
        match language_layer(bytes, &lower) {
            Ok(layer) => entries.extend(layer),
            // A pack's broken file costs the player that file, not every text of the game.
            Err(error) if index > 0 => {
                log::warn!("skipping a resource pack's language file: {error}")
            }
            Err(error) => return Err(error),
        }
        if entries.len() > MAX_LANG_ENTRIES {
            return Err(Error::InvalidMetadata(format!(
                "{lower}.json has too many entries"
            )));
        }
    }
    if layers.is_empty() {
        return Err(Error::MissingFile(format!("minecraft/lang/{lower}.json")));
    }
    Ok(entries)
}

/// The texts of one language file. Numbers and switches are texts, too, as in the real 1.21.11 client.
fn language_layer(bytes: &[u8], lower: &str) -> Result<HashMap<String, String>> {
    if bytes.len() > MAX_JSON_LANG_BYTES {
        return Err(Error::AssetTooLarge(lower.to_owned()));
    }
    let layer: HashMap<String, Value> = loose_json::read(bytes)
        .map_err(|e| Error::InvalidMetadata(format!("{lower}.json: {e}")))?;
    let text = |value| match value {
        Value::String(text) => Some(text),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(switch) => Some(switch.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    };
    Ok(layer
        .into_iter()
        .filter_map(|(key, value)| Some((key, text(value)?)))
        .filter(|(_, text)| text.matches('%').count() <= MAX_PLACES)
        .collect())
}

fn merge_meta(map: &mut HashMap<String, LanguageInfo>, bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_META_BYTES {
        return Err(Error::UnsupportedImage("pack.mcmeta is too large".into()));
    }
    let meta: PackMeta = loose_json::read(bytes)
        .map_err(|e| Error::UnsupportedImage(format!("pack.mcmeta: {e}")))?;
    // Both real clients list a pack whose languages they cannot read.
    let Ok(entries) = serde_json::from_value::<HashMap<String, RawLanguage>>(meta.language) else {
        return Ok(());
    };
    if entries.len() > MAX_LANGUAGES {
        return Err(Error::UnsupportedImage(
            "pack.mcmeta has too many languages".into(),
        ));
    }
    for (code, raw) in entries {
        if !valid_code(&code) {
            continue;
        }
        let Some(name) = raw.name.filter(|n| !n.is_empty()) else {
            continue;
        };
        map.insert(
            code.clone(),
            LanguageInfo {
                code,
                name,
                region: raw.region,
                bidirectional: raw.bidirectional,
            },
        );
    }
    Ok(())
}

fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= MAX_CODE_LEN
        && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::MinecraftDir;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mako-lang-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_store(root: &Path, objects: &[(&str, Vec<u8>)]) -> AssetStore {
        std::fs::create_dir_all(root.join("assets/indexes")).unwrap();
        let mut entries = String::new();
        for (i, (name, bytes)) in objects.iter().enumerate() {
            let hash = format!("{i:040x}");
            let dir = root.join("assets/objects").join(&hash[..2]);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(&hash), bytes).unwrap();
            if i > 0 {
                entries.push(',');
            }
            entries.push_str(&format!(
                r#""{name}":{{"hash":"{hash}","size":{}}}"#,
                bytes.len()
            ));
        }
        let index = format!(r#"{{"objects":{{{entries}}}}}"#);
        std::fs::write(root.join("assets/indexes/1.8.json"), index).unwrap();
        MinecraftDir::at(root).asset_store("1.8").unwrap()
    }

    fn write_jar(root: &Path, entries: &[(&str, Vec<u8>)]) -> VersionJar {
        let dir = root.join("versions/1.8.9");
        std::fs::create_dir_all(&dir).unwrap();
        let file = std::fs::File::create(dir.join("1.8.9.jar")).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        MinecraftDir::at(root).version("1.8.9").unwrap()
    }

    fn meta(language: &str) -> Vec<u8> {
        format!(r#"{{"pack":{{"pack_format":1}},"language":{{{language}}}}}"#).into_bytes()
    }

    #[test]
    fn lists_languages_sorted_with_en_us() {
        let root = scratch("list");
        let store = write_store(
            &root,
            &[(
                "pack.mcmeta",
                meta(
                    r#""cs_CZ":{"name":"Čeština","region":"Česko","bidirectional":false},"af_ZA":{"name":"Afrikaans","region":"Suid-Afrika","bidirectional":false},"ar_SA":{"name":"العربية","region":"العالم العربي","bidirectional":true}"#,
                ),
            )],
        );
        let mut jar = write_jar(
            &root,
            &[("assets/minecraft/lang/en_US.lang", b"a=b".to_vec())],
        );
        let list = languages(&mut jar, &store).unwrap();
        let codes: Vec<&str> = list.iter().map(|l| l.code.as_str()).collect();
        assert_eq!(codes, ["af_ZA", "ar_SA", "cs_CZ", "en_US"]);
        let cs = list.iter().find(|l| l.code == "cs_CZ").unwrap();
        assert_eq!(cs.name, "Čeština");
        assert_eq!(cs.region, "Česko");
        assert!(!cs.bidirectional);
        assert!(
            list.iter()
                .find(|l| l.code == "ar_SA")
                .unwrap()
                .bidirectional
        );
        let en = list.iter().find(|l| l.code == "en_US").unwrap();
        assert_eq!(en.display(), "English (US)");
        assert_eq!(cs.display(), "Čeština (Česko)");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn merges_jar_and_index_pack_mcmeta() {
        let root = scratch("merge");
        let store = write_store(
            &root,
            &[(
                "pack.mcmeta",
                meta(
                    r#""cs_CZ":{"name":"Čeština","region":"Česko"},"de_DE":{"name":"Deutsch","region":"Deutschland"}"#,
                ),
            )],
        );
        let mut jar = write_jar(
            &root,
            &[(
                "pack.mcmeta",
                meta(
                    r#""fr_FR":{"name":"Français","region":"France"},"cs_CZ":{"name":"Old","region":"Old"}"#,
                ),
            )],
        );
        let list = languages(&mut jar, &store).unwrap();
        let codes: Vec<&str> = list.iter().map(|l| l.code.as_str()).collect();
        assert_eq!(codes, ["cs_CZ", "de_DE", "en_US", "fr_FR"]);
        let cs = list.iter().find(|l| l.code == "cs_CZ").unwrap();
        assert_eq!(cs.name, "Čeština");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn skips_bad_codes_and_nameless_entries() {
        let root = scratch("bad");
        let store = write_store(
            &root,
            &[(
                "pack.mcmeta",
                meta(
                    r#""../evil":{"name":"X","region":"Y"},"bad-code":{"name":"X","region":"Y"},"averylongcodeexceeding16":{"name":"X","region":"Y"},"":{"name":"X","region":"Y"},"no_name":{"region":"Y"},"empty_name":{"name":"","region":"Y"},"ok_1":{"name":"Ok","region":"One"}"#,
                ),
            )],
        );
        let mut jar = write_jar(&root, &[]);
        let list = languages(&mut jar, &store).unwrap();
        let codes: Vec<&str> = list.iter().map(|l| l.code.as_str()).collect();
        assert_eq!(codes, ["en_US", "ok_1"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn en_us_present_without_pack_mcmeta() {
        let root = scratch("none");
        let store = write_store(&root, &[]);
        let mut jar = write_jar(
            &root,
            &[("assets/minecraft/lang/en_US.lang", b"a=b".to_vec())],
        );
        let list = languages(&mut jar, &store).unwrap();
        assert_eq!(list, vec![LanguageInfo::english()]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_oversized_and_invalid_pack_mcmeta() {
        let root = scratch("big");
        let mut huge = br#"{"language":{},"pad":""#.to_vec();
        huge.extend(std::iter::repeat_n(b'x', MAX_META_BYTES + 1));
        huge.extend(br#""}"#);
        let store = write_store(&root, &[("pack.mcmeta", huge)]);
        let mut jar = write_jar(&root, &[]);
        assert!(matches!(
            languages(&mut jar, &store),
            Err(Error::UnsupportedImage(_))
        ));

        let root = scratch("badjson");
        let store = write_store(&root, &[("pack.mcmeta", b"not json".to_vec())]);
        let mut jar = write_jar(&root, &[]);
        assert!(matches!(
            languages(&mut jar, &store),
            Err(Error::UnsupportedImage(_))
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reads_language_by_code() {
        let root = scratch("read");
        let store = write_store(
            &root,
            &[(
                "minecraft/lang/cs_CZ.lang",
                "menu.game=Hra\n".as_bytes().to_vec(),
            )],
        );
        let mut jar = write_jar(
            &root,
            &[(
                "assets/minecraft/lang/en_US.lang",
                b"menu.game=Game\n".to_vec(),
            )],
        );
        assert_eq!(
            read_language(&mut jar, &store, "en_US").unwrap(),
            b"menu.game=Game\n"
        );
        assert_eq!(
            read_language(&mut jar, &store, "cs_CZ").unwrap(),
            "menu.game=Hra\n".as_bytes()
        );
        assert!(matches!(
            read_language(&mut jar, &store, "de_DE"),
            Err(Error::MissingFile(_))
        ));
        assert!(matches!(
            read_language(&mut jar, &store, "../evil"),
            Err(Error::MissingFile(_))
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_oversized_language_file() {
        let root = scratch("biglang");
        let store = write_store(
            &root,
            &[("minecraft/lang/cs_CZ.lang", vec![b'x'; MAX_LANG_BYTES + 1])],
        );
        let mut jar = write_jar(&root, &[]);
        assert!(matches!(
            read_language(&mut jar, &store, "cs_CZ"),
            Err(Error::UnsupportedImage(_))
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reads_json_languages_for_modern_versions() {
        let root = scratch("json");
        let store = write_store(
            &root,
            &[(
                "minecraft/lang/cs_cz.json",
                br#"{"menu.game":"Hra"}"#.to_vec(),
            )],
        );
        let mut jar = write_jar(
            &root,
            &[(
                "assets/minecraft/lang/en_us.json",
                format!(r#"{{"menu.game":"Game","many":"{}"}}"#, "%1$s".repeat(1000)).into_bytes(),
            )],
        );

        let en = read_language_json(&mut jar, &store, "en_US").unwrap();
        assert_eq!(en.get("many"), None);
        assert_eq!(en.get("menu.game").map(String::as_str), Some("Game"));

        let cs = read_language_json(&mut jar, &store, "cs_CZ").unwrap();
        assert_eq!(cs.get("menu.game").map(String::as_str), Some("Hra"));

        assert!(matches!(
            read_language_json(&mut jar, &store, "../evil"),
            Err(Error::MissingFile(_))
        ));

        let bad_store = write_store(
            &root,
            &[("minecraft/lang/de_de.json", b"{not json".to_vec())],
        );
        assert!(matches!(
            read_language_json(&mut jar, &bad_store, "de_de"),
            Err(Error::InvalidMetadata(_))
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    /// What the real 1.21.11 client shows with each of these files in a pack.
    #[test]
    fn a_pack_with_a_broken_language_file_leaves_the_texts_of_the_game() {
        use crate::loose_json::recorded::{V1211, recording};
        let recorded = recording(V1211);
        let root = scratch("words");
        let own = br#"{"gui.done":"Done","gui.cancel":"Cancel","gui.back":"Back"}"#;
        let store = write_store(&root, &[]);
        for (name, text) in [
            ("plain", r#"{"gui.done": "Ready", "probe.word": "hello"}"#),
            (
                "trailing_comma",
                r#"{"gui.done": "Ready", "probe.word": "hello",}"#,
            ),
            (
                "comment",
                "{\"gui.done\": \"Ready\", // a note\n\"probe.word\": \"hello\"}",
            ),
            ("no_json", "gui.done=Ready"),
            ("empty", ""),
            (
                "number",
                r#"{"gui.done": "Ready", "probe.word": 5, "gui.cancel": "Stop"}"#,
            ),
            (
                "true",
                r#"{"gui.done": "Ready", "probe.word": true, "gui.cancel": "Stop"}"#,
            ),
            ("null", r#"{"gui.done": "Ready", "probe.word": null}"#),
            (
                "object",
                r#"{"gui.done": "Ready", "probe.word": {"a": "b"}}"#,
            ),
            ("list", r#"{"gui.done": "Ready", "probe.word": ["a"]}"#),
        ] {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for (path, bytes) in [
                (
                    "pack.mcmeta",
                    &br#"{"pack":{"pack_format":1,"description":"x"}}"#[..],
                ),
                ("assets/minecraft/lang/en_us.json", text.as_bytes()),
            ] {
                zip.start_file(path, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(bytes).unwrap();
            }
            let pack = zip.finish().unwrap().into_inner();
            let pack = crate::ResourcePack::from_zip(name.into(), pack).unwrap();
            let mut jar = write_jar(&root, &[("assets/minecraft/lang/en_us.json", own.to_vec())])
                .with_packs(vec![pack]);
            let words = read_language_json(&mut jar, &store, "en_us").unwrap();
            let real = &recorded["words"][format!("words_{name}.zip")];
            for (key, real) in real.as_object().unwrap() {
                let ours = words.get(key).map_or("(missing)", String::as_str);
                assert_eq!(ours, real, "{name} {key}");
            }
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
