use serde_json::{Map, Value};

use crate::keys;
use crate::report::{Reason, Unmapped, note};

const MAX_LINES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyMode {
    Names,
    NamesAndCodes,
    Skip,
}

const FIRST_NAMED_KEYS_VERSION: i32 = 1519;
const MAX_GUI_SCALE: i32 = 3;
const TOGGLES: &[(&str, &str)] = &[
    ("toggleSprint", mako_mods::TOGGLE_SPRINT),
    ("toggleCrouch", mako_mods::TOGGLE_SNEAK),
];

enum Kind {
    Bool,
    Unit,
    Int(i32, i32),
    Fov,
    GuiScale,
}

const FIELDS: &[(&str, Kind)] = &[
    ("fov", Kind::Fov),
    ("renderDistance", Kind::Int(2, 64)),
    ("maxFps", Kind::Int(10, 260)),
    ("guiScale", Kind::GuiScale),
    ("mipmapLevels", Kind::Int(0, 4)),
    ("particles", Kind::Int(0, 2)),
    ("chatVisibility", Kind::Int(0, 2)),
    ("gamma", Kind::Unit),
    ("mouseSensitivity", Kind::Unit),
    ("chatOpacity", Kind::Unit),
    ("chatScale", Kind::Unit),
    ("chatWidth", Kind::Unit),
    ("chatHeightFocused", Kind::Unit),
    ("chatHeightUnfocused", Kind::Unit),
    ("enableVsync", Kind::Bool),
    ("fullscreen", Kind::Bool),
    ("invertYMouse", Kind::Bool),
    ("fancyGraphics", Kind::Bool),
    ("bobView", Kind::Bool),
    ("entityShadows", Kind::Bool),
    ("allowBlockAlternatives", Kind::Bool),
    ("chatColors", Kind::Bool),
    ("chatLinks", Kind::Bool),
    ("chatLinksPrompt", Kind::Bool),
    ("reducedDebugInfo", Kind::Bool),
    ("forceUnicodeFont", Kind::Bool),
    ("advancedItemTooltips", Kind::Bool),
    ("modelPart_cape", Kind::Bool),
    ("modelPart_jacket", Kind::Bool),
    ("modelPart_left_sleeve", Kind::Bool),
    ("modelPart_right_sleeve", Kind::Bool),
    ("modelPart_left_pants_leg", Kind::Bool),
    ("modelPart_right_pants_leg", Kind::Bool),
    ("modelPart_hat", Kind::Bool),
];

const ACTION_IDS: &[&str] = &[
    "key.attack",
    "key.use",
    "key.forward",
    "key.left",
    "key.back",
    "key.right",
    "key.jump",
    "key.sneak",
    "key.sprint",
    "key.drop",
    "key.inventory",
    "key.chat",
    "key.playerlist",
    "key.pickItem",
    "key.command",
    "key.screenshot",
    "key.togglePerspective",
    "key.smoothCamera",
    "key.streamStartStop",
    "key.streamPauseUnpause",
    "key.streamCommercial",
    "key.streamToggleMic",
    "key.fullscreen",
    "key.spectatorOutlines",
    "key.hotbar.1",
    "key.hotbar.2",
    "key.hotbar.3",
    "key.hotbar.4",
    "key.hotbar.5",
    "key.hotbar.6",
    "key.hotbar.7",
    "key.hotbar.8",
    "key.hotbar.9",
];

#[derive(Debug, Default)]
pub(crate) struct Mapped {
    pub lines: Vec<String>,
    pub sounds: Vec<(String, f32)>,
    pub enable: Vec<&'static str>,
    pub unmapped: Vec<Unmapped>,
}

pub(crate) const SOUND_CATEGORIES: &[&str] = &[
    "master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient",
];
const MODERN_SOUND_CATEGORIES: &[&str] = &["voice", "ui"];
const MAX_PACKS: usize = 64;
const MAX_PACK_CHARS: usize = 128;
const BUILTIN_PACKS: &[&str] = &["vanilla", "fabric", "programmer_art", "high_contrast"];

enum KeyOutcome {
    Code(i32),
    Skipped(Reason),
    Ignore,
}

fn plain(text: &str) -> &str {
    text.trim().trim_matches('"')
}

fn int(text: &str, low: i32, high: i32) -> Option<i32> {
    let value = plain(text).parse::<f64>().ok()?;
    if !value.is_finite() || value.fract() != 0.0 {
        return None;
    }
    let number = value as i32;
    (low..=high).contains(&number).then_some(number)
}

fn gui_scale(text: &str) -> Option<i32> {
    let value = plain(text).parse::<f64>().ok()?;
    if !value.is_finite() || value.fract() != 0.0 || value < 0.0 {
        return None;
    }
    Some(value.min(f64::from(MAX_GUI_SCALE)) as i32)
}

fn named_keys(version: &str) -> bool {
    let mut parts = plain(version)
        .trim_start_matches('v')
        .split('_')
        .map(|part| part.parse::<u32>());
    match (parts.next(), parts.next()) {
        (Some(Ok(1)), Some(Ok(minor))) => minor >= 13,
        (Some(Ok(major)), _) => major > 1,
        _ => false,
    }
}

pub(crate) fn key_mode(pairs: &[(String, String)]) -> KeyMode {
    let last = |name: &str| {
        pairs
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let named = match last("version").and_then(|text| plain(text).parse::<i32>().ok()) {
        Some(version) => version >= FIRST_NAMED_KEYS_VERSION,
        None => last("lastLaunchedVersion").is_some_and(named_keys),
    };
    if named {
        KeyMode::Names
    } else {
        KeyMode::NamesAndCodes
    }
}

pub(crate) fn key_code(value: &str, mode: KeyMode) -> Option<i32> {
    match key_outcome(value, mode) {
        KeyOutcome::Code(code) => Some(code),
        KeyOutcome::Skipped(_) | KeyOutcome::Ignore => None,
    }
}

fn unit(text: &str) -> Option<f32> {
    let value = plain(text).parse::<f32>().ok()?;
    (0.0..=1.0).contains(&value).then_some(value)
}

fn fov(text: &str) -> Option<String> {
    let value = plain(text).parse::<f32>().ok()?;
    let degrees = if (-1.0..=1.0).contains(&value) {
        70.0 + value * 40.0
    } else {
        value
    };
    (30.0..=110.0)
        .contains(&degrees)
        .then(|| (degrees.round() as i32).to_string())
}

fn flag(text: &str) -> Option<&'static str> {
    match plain(text) {
        "true" => Some("true"),
        "false" => Some("false"),
        _ => None,
    }
}

fn lang(text: &str) -> Option<String> {
    let (language, region) = plain(text).split_once('_')?;
    let valid = |part: &str| {
        !part.is_empty() && part.len() <= 8 && part.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    (valid(language) && valid(region)).then(|| {
        format!(
            "{}_{}",
            language.to_ascii_lowercase(),
            region.to_ascii_uppercase()
        )
    })
}

fn video(key: &str, value: &str) -> Option<(String, String)> {
    match key {
        "graphicsMode" => {
            int(value, 0, 2).map(|n| ("fancyGraphics".to_string(), (n >= 1).to_string()))
        }
        "ao" => {
            let number = match plain(value) {
                "true" => Some(2),
                "false" => Some(0),
                _ => int(value, 0, 2),
            };
            number.map(|n| (key.to_string(), n.to_string()))
        }
        "renderClouds" => {
            let clouds = match plain(value) {
                "true" | "fancy" => "true",
                "fast" => "fast",
                "false" | "off" => "false",
                _ => return None,
            };
            Some((key.to_string(), clouds.to_string()))
        }
        "lang" => lang(value).map(|text| (key.to_string(), text)),
        _ => {
            let (_, kind) = FIELDS.iter().find(|(name, _)| *name == key)?;
            let text = match kind {
                Kind::Bool => flag(value)?.to_string(),
                Kind::Unit => unit(value)?.to_string(),
                Kind::Int(low, high) => int(value, *low, *high)?.to_string(),
                Kind::Fov => fov(value)?,
                Kind::GuiScale => gui_scale(value)?.to_string(),
            };
            Some((key.to_string(), text))
        }
    }
}

fn valid_pack(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= MAX_PACK_CHARS
        && !name.starts_with('.')
        && !name.contains("..")
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

fn resource_packs(value: &str) -> Option<String> {
    let names: Vec<String> = serde_json::from_str(value.trim()).ok()?;
    let modern = names
        .iter()
        .any(|name| name.starts_with("file/") || BUILTIN_PACKS.contains(&name.as_str()));
    let mut packs: Vec<String> = Vec::new();
    for name in names.iter().take(MAX_PACKS * 2) {
        let name = if modern {
            match name.strip_prefix("file/") {
                Some(file) => file,
                None => continue,
            }
        } else {
            name.as_str()
        };
        if valid_pack(name) && !packs.iter().any(|known| known == name) {
            packs.push(name.to_string());
        }
    }
    if modern {
        packs.reverse();
    }
    packs.truncate(MAX_PACKS);
    serde_json::to_string(&packs).ok()
}

pub(crate) fn add_enabled_packs(lines: &mut Vec<String>, others: &[Vec<(String, String)>]) {
    const PREFIX: &str = "resourcePacks:";
    let names = |json: &str| serde_json::from_str::<Vec<String>>(json).unwrap_or_default();
    let at = lines.iter().position(|line| line.starts_with(PREFIX));
    let mut packs = at.map_or_else(Vec::new, |at| names(&lines[at][PREFIX.len()..]));
    let before = packs.len();
    for (_, value) in others
        .iter()
        .flatten()
        .filter(|(key, _)| key == "resourcePacks")
    {
        for name in resource_packs(value)
            .map(|json| names(&json))
            .unwrap_or_default()
        {
            if packs.len() < MAX_PACKS && !packs.contains(&name) {
                packs.push(name);
            }
        }
    }
    if packs.len() == before {
        return;
    }
    let Ok(json) = serde_json::to_string(&packs) else {
        return;
    };
    let line = format!("{PREFIX}{json}");
    match at {
        Some(at) => lines[at] = line,
        None => lines.push(line),
    }
}

fn is_bound(value: &str) -> bool {
    let text = plain(value);
    !text.is_empty() && text != "0" && text != "key.keyboard.unknown"
}

fn key_outcome(value: &str, mode: KeyMode) -> KeyOutcome {
    let text = plain(value);
    if let Some(code) = keys::from_name(text) {
        return KeyOutcome::Code(code);
    }
    match text.parse::<i32>() {
        Ok(code) if mode == KeyMode::NamesAndCodes && keys::is_code(code) => KeyOutcome::Code(code),
        Ok(_) => KeyOutcome::Skipped(Reason::KeyCodesUnknown),
        Err(_) => KeyOutcome::Ignore,
    }
}

fn set(entries: &mut Vec<(String, String)>, key: String, value: String) {
    match entries.iter_mut().find(|(existing, _)| *existing == key) {
        Some(entry) => entry.1 = value,
        None => entries.push((key, value)),
    }
}

pub(crate) fn parse_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .take(MAX_LINES)
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect()
}

pub(crate) fn json_pairs(map: &Map<String, Value>) -> Vec<(String, String)> {
    map.iter()
        .take(MAX_LINES)
        .filter_map(|(key, value)| {
            let text = match value {
                Value::String(text) => text.clone(),
                Value::Number(number) => number.to_string(),
                Value::Bool(on) => on.to_string(),
                _ => return None,
            };
            Some((key.clone(), text))
        })
        .collect()
}

pub(crate) fn map_options(pairs: &[(String, String)], mode: KeyMode) -> Mapped {
    let mut entries = Vec::new();
    let mut unmapped = Vec::new();
    let mut sounds: Vec<(String, f32)> = Vec::new();
    let mut toggles: Vec<(&'static str, bool)> = Vec::new();
    let mut keys_skipped = false;
    for (key, value) in pairs {
        if let Some(category) = key.strip_prefix("soundCategory_") {
            if SOUND_CATEGORIES.contains(&category) {
                if let Some(volume) = unit(value) {
                    match sounds.iter_mut().find(|(name, _)| name == category) {
                        Some(entry) => entry.1 = volume,
                        None => sounds.push((category.to_string(), volume)),
                    }
                }
            } else if MODERN_SOUND_CATEGORIES.contains(&category) {
                unmapped.push(note(key, Reason::NoEquivalent));
            }
        } else if key == "resourcePacks" {
            if let Some(packs) = resource_packs(value) {
                set(&mut entries, key.clone(), packs);
            }
        } else if let Some(id) = key.strip_prefix("key_") {
            if !id.starts_with("key.") {
                continue;
            }
            if mode == KeyMode::Skip {
                keys_skipped = true;
                continue;
            }
            if !ACTION_IDS.contains(&id) {
                if is_bound(value) {
                    unmapped.push(note(key, Reason::NoEquivalent));
                }
                continue;
            }
            match key_outcome(value, mode) {
                KeyOutcome::Code(keys::RESERVED_CODE) => {
                    unmapped.push(note(key, Reason::ReservedKey));
                }
                KeyOutcome::Code(code) => set(&mut entries, key.clone(), code.to_string()),
                KeyOutcome::Skipped(reason) => unmapped.push(note(key, reason)),
                KeyOutcome::Ignore => {}
            }
        } else if let Some(&(_, id)) = TOGGLES.iter().find(|(name, _)| *name == key.as_str()) {
            if let Some(on) = flag(value) {
                let on = on == "true";
                match toggles.iter_mut().find(|entry| entry.0 == id) {
                    Some(entry) => entry.1 = on,
                    None => toggles.push((id, on)),
                }
            }
        } else if let Some((name, text)) = video(key, value) {
            set(&mut entries, name, text);
        }
    }
    if keys_skipped {
        unmapped.push(note("key binds", Reason::KeyBindsSkipped));
    }
    Mapped {
        lines: entries
            .into_iter()
            .map(|(key, value)| format!("{key}:{value}"))
            .collect(),
        sounds,
        enable: toggles
            .into_iter()
            .filter_map(|(id, on)| on.then_some(id))
            .collect(),
        unmapped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(text: &str, mode: KeyMode) -> Mapped {
        map_options(&parse_pairs(text), mode)
    }

    #[test]
    fn values_use_the_units_of_the_mako_options_file() {
        let mapped = map(
            "fov:70.0\nmouseSensitivity:0.5\ngamma:1.0\nrenderDistance:12\nmaxFps:260\nguiScale:2\n\
             enableVsync:true\nfullscreen:false\ninvertYMouse:false\nmipmapLevels:4\nparticles:1\n",
            KeyMode::Names,
        );
        assert_eq!(
            mapped.lines,
            [
                "fov:70",
                "mouseSensitivity:0.5",
                "gamma:1",
                "renderDistance:12",
                "maxFps:260",
                "guiScale:2",
                "enableVsync:true",
                "fullscreen:false",
                "invertYMouse:false",
                "mipmapLevels:4",
                "particles:1",
            ]
        );
        assert!(mapped.unmapped.is_empty());
    }

    #[test]
    fn modern_normalized_fov_becomes_degrees_and_degrees_stay() {
        let fov = |text: &str| map(text, KeyMode::Names).lines;
        assert_eq!(fov("fov:0.0"), ["fov:70"]);
        assert_eq!(fov("fov:1.0"), ["fov:110"]);
        assert_eq!(fov("fov:-1.0"), ["fov:30"]);
        assert_eq!(fov("fov:0.5"), ["fov:90"]);
        assert_eq!(fov("fov:70"), ["fov:70"]);
        assert_eq!(fov("fov:\"110\""), ["fov:110"]);
    }

    #[test]
    fn sound_categories_become_volumes() {
        let mapped = map(
            "soundCategory_master:0.5\nsoundCategory_music:0\nsoundCategory_record:1.0\n\
             soundCategory_hostile:2\nsoundCategory_voice:1\nsoundCategory_ui:0.3\n\
             soundCategory_weird:1\nsoundCategory_master:0.75\n",
            KeyMode::Names,
        );
        assert!(mapped.lines.is_empty());
        assert_eq!(
            mapped.sounds,
            [
                ("master".to_string(), 0.75),
                ("music".to_string(), 0.0),
                ("record".to_string(), 1.0)
            ]
        );
        assert_eq!(
            mapped.unmapped,
            [
                note("soundCategory_voice", Reason::NoEquivalent),
                note("soundCategory_ui", Reason::NoEquivalent)
            ]
        );
    }

    #[test]
    fn legacy_resource_pack_order_is_kept() {
        let mapped = map(
            "resourcePacks:[\"Top.zip\",\"Bottom Pack\",\"../evil\",\"a/b.zip\",\"Top.zip\"]\n",
            KeyMode::Names,
        );
        assert_eq!(
            mapped.lines,
            ["resourcePacks:[\"Top.zip\",\"Bottom Pack\"]"]
        );
        assert_eq!(
            map("resourcePacks:[]\n", KeyMode::Names).lines,
            ["resourcePacks:[]"]
        );
        assert!(
            map("resourcePacks:Top.zip\n", KeyMode::Names)
                .lines
                .is_empty()
        );
    }

    #[test]
    fn modern_resource_packs_are_reversed_and_lose_builtins() {
        let mapped = map(
            "resourcePacks:[\"vanilla\",\"fabric\",\"file/Bottom.zip\",\"programmer_art\",\"file/Top\"]\n",
            KeyMode::Names,
        );
        assert_eq!(mapped.lines, ["resourcePacks:[\"Top\",\"Bottom.zip\"]"]);
        assert_eq!(
            map("resourcePacks:[\"vanilla\"]\n", KeyMode::Names).lines,
            ["resourcePacks:[]"]
        );
    }

    #[test]
    fn values_outside_the_known_range_or_unit_are_skipped() {
        let mapped = map(
            "fov:1.5\nfov:NaN\nfov:200\nmouseSensitivity:7\nrenderDistance:99\nmaxFps:5\nguiScale:-1\n\
             guiScale:x\nenableVsync:maybe\nunknownOption:1\nparticles:x\ntoggleSprint:maybe\n::\n",
            KeyMode::Names,
        );
        assert!(mapped.lines.is_empty());
    }

    #[test]
    fn modern_video_values_are_converted() {
        let mapped = map(
            "graphicsMode:2\nao:false\nrenderClouds:\"fast\"\nlang:en_us\nfov:\"90\"\n",
            KeyMode::Names,
        );
        assert_eq!(
            mapped.lines,
            [
                "fancyGraphics:true",
                "ao:0",
                "renderClouds:fast",
                "lang:en_US",
                "fov:90"
            ]
        );
        assert_eq!(
            map(
                "graphicsMode:0\nao:true\nrenderClouds:true\nao:1\n",
                KeyMode::Names
            )
            .lines,
            ["fancyGraphics:false", "ao:1", "renderClouds:true"]
        );
    }

    #[test]
    fn later_values_replace_earlier_ones() {
        let mapped = map("fov:60\nrenderDistance:8\nfov:80\n", KeyMode::Names);
        assert_eq!(mapped.lines, ["fov:80", "renderDistance:8"]);
    }

    #[test]
    fn modern_key_names_become_lwjgl2_codes() {
        let mapped = map(
            "key_key.forward:key.keyboard.w\nkey_key.attack:key.mouse.left\n\
             key_key.use:key.mouse.right\nkey_key.sneak:key.keyboard.left.shift\n\
             key_key.hotbar.1:key.keyboard.1\nkey_key.pickItem:key.mouse.middle\n\
             key_key.sprint:key.keyboard.left.control\nkey_key.drop:key.keyboard.unknown\n",
            KeyMode::Names,
        );
        assert_eq!(
            mapped.lines,
            [
                "key_key.forward:17",
                "key_key.attack:-100",
                "key_key.use:-99",
                "key_key.sneak:42",
                "key_key.hotbar.1:2",
                "key_key.pickItem:-98",
                "key_key.sprint:29",
                "key_key.drop:0",
            ]
        );
        assert!(mapped.unmapped.is_empty());
    }

    #[test]
    fn numeric_key_codes_are_trusted_only_for_vanilla_files() {
        let text = "key_key.jump:57\nkey_key.attack:-100\nkey_key.chat:9999\n";
        let vanilla = map(text, KeyMode::NamesAndCodes);
        assert_eq!(vanilla.lines, ["key_key.jump:57", "key_key.attack:-100"]);
        assert_eq!(
            vanilla.unmapped,
            [note("key_key.chat", Reason::KeyCodesUnknown)]
        );
        let other = map(text, KeyMode::Names);
        assert!(other.lines.is_empty());
        assert_eq!(other.unmapped.len(), 3);
        assert!(
            other
                .unmapped
                .iter()
                .all(|u| u.reason == Reason::KeyCodesUnknown)
        );
    }

    #[test]
    fn right_shift_and_unknown_actions_are_listed_not_written() {
        let mapped = map(
            "key_key.sneak:key.keyboard.right.shift\nkey_key.swapOffhand:key.keyboard.f\n\
             key_key.advancements:key.keyboard.unknown\nkey_Zoom Key:key.keyboard.z\n",
            KeyMode::Names,
        );
        assert!(mapped.lines.is_empty());
        assert_eq!(
            mapped.unmapped,
            [
                note("key_key.sneak", Reason::ReservedKey),
                note("key_key.swapOffhand", Reason::NoEquivalent),
            ]
        );
    }

    #[test]
    fn skip_mode_drops_every_key_line_and_says_so_once() {
        let mapped = map(
            "fov:80\nkey_key.forward:key.keyboard.w\nkey_key.jump:key.keyboard.space\n",
            KeyMode::Skip,
        );
        assert_eq!(mapped.lines, ["fov:80"]);
        assert_eq!(
            mapped.unmapped,
            [note("key binds", Reason::KeyBindsSkipped)]
        );
    }

    #[test]
    fn gui_scale_keeps_the_four_vanilla_steps_and_clamps_bigger_modern_ones() {
        let scale = |text: &str| map(text, KeyMode::Names).lines;
        assert_eq!(scale("guiScale:0"), ["guiScale:0"]);
        assert_eq!(scale("guiScale:2"), ["guiScale:2"]);
        assert_eq!(scale("guiScale:3"), ["guiScale:3"]);
        assert_eq!(scale("guiScale:4"), ["guiScale:3"]);
        assert_eq!(scale("guiScale:\"6\""), ["guiScale:3"]);
        assert!(scale("guiScale:1.5").is_empty());
    }

    #[test]
    fn render_distance_goes_up_to_the_mako_limit() {
        let distance = |text: &str| map(text, KeyMode::Names).lines;
        assert_eq!(distance("renderDistance:64"), ["renderDistance:64"]);
        assert_eq!(distance("renderDistance:2"), ["renderDistance:2"]);
        assert!(distance("renderDistance:65").is_empty());
        assert!(distance("renderDistance:1").is_empty());
    }

    #[test]
    fn text_and_tooltip_options_are_imported() {
        let mapped = map(
            "forceUnicodeFont:true\nadvancedItemTooltips:true\nchatColors:false\n",
            KeyMode::Names,
        );
        assert_eq!(
            mapped.lines,
            [
                "forceUnicodeFont:true",
                "advancedItemTooltips:true",
                "chatColors:false"
            ]
        );
    }

    #[test]
    fn toggle_options_enable_the_matching_mods_only_when_on() {
        let on = map("toggleSprint:true\ntoggleCrouch:false\n", KeyMode::Names);
        assert_eq!(on.enable, [mako_mods::TOGGLE_SPRINT]);
        let both = map("toggleSprint:true\ntoggleCrouch:true\n", KeyMode::Names);
        assert_eq!(
            both.enable,
            [mako_mods::TOGGLE_SPRINT, mako_mods::TOGGLE_SNEAK]
        );
        let later_off = map("toggleSprint:true\ntoggleSprint:false\n", KeyMode::Names);
        assert!(later_off.enable.is_empty());
        assert!(later_off.lines.is_empty());
    }

    #[test]
    fn key_format_follows_the_game_version_of_the_file() {
        let mode = |text: &str| key_mode(&parse_pairs(text));
        assert_eq!(mode("fov:0.0\nkey_key.jump:57\n"), KeyMode::NamesAndCodes);
        assert_eq!(mode("version:922\n"), KeyMode::NamesAndCodes);
        assert_eq!(mode("version:1519\n"), KeyMode::Names);
        assert_eq!(mode("version:4790\n"), KeyMode::Names);
        assert_eq!(mode("lastLaunchedVersion:v1_8\n"), KeyMode::NamesAndCodes);
        assert_eq!(mode("lastLaunchedVersion:v1_12\n"), KeyMode::NamesAndCodes);
        assert_eq!(mode("lastLaunchedVersion:v1_21_4\n"), KeyMode::Names);
        assert_eq!(mode("lastLaunchedVersion:v26_2\n"), KeyMode::Names);
        assert_eq!(
            mode("version:922\nlastLaunchedVersion:v1_21_4\n"),
            KeyMode::NamesAndCodes
        );
    }

    #[test]
    fn legacy_key_codes_import_when_the_file_is_a_1_8_file() {
        let text = "version:922\nkey_key.forward:17\nkey_key.sprint:29\nkey_key.attack:-100\n\
                    key_key.jump:key.keyboard.space\n";
        let pairs = parse_pairs(text);
        let mapped = map_options(&pairs, key_mode(&pairs));
        assert_eq!(
            mapped.lines,
            [
                "key_key.forward:17",
                "key_key.sprint:29",
                "key_key.attack:-100",
                "key_key.jump:57"
            ]
        );
        assert!(mapped.unmapped.is_empty());
    }

    #[test]
    fn mod_keys_resolve_names_and_codes() {
        assert_eq!(key_code("key.keyboard.c", KeyMode::Names), Some(46));
        assert_eq!(key_code("46", KeyMode::NamesAndCodes), Some(46));
        assert_eq!(key_code("46", KeyMode::Names), None);
        assert_eq!(key_code("-98", KeyMode::NamesAndCodes), Some(-98));
        assert_eq!(key_code("9999", KeyMode::NamesAndCodes), None);
        assert_eq!(key_code("nonsense", KeyMode::NamesAndCodes), None);
    }

    #[test]
    fn mapped_lines_are_understood_by_the_mako_option_names() {
        let mapped = map("modelPart_hat:false\nchatOpacity:0.5\n", KeyMode::Names);
        assert_eq!(mapped.lines, ["modelPart_hat:false", "chatOpacity:0.5"]);
    }
}
