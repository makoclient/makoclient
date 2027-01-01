use std::path::PathBuf;

use mako_mods::{CrosshairPixels, ModConfig, Placement, SettingKind, SettingValue, format_color};
use serde::Serialize;

use crate::merge::{option_value, same_value};
use crate::report::{Client, ImportReport, ServerImport, Unmapped};
use crate::saved::SavedFiles;

const CONTROL_OPTIONS: &[&str] = &["mouseSensitivity", "invertYMouse"];

const LABELS: &[(&str, &str)] = &[
    ("fov", "FOV"),
    ("renderDistance", "Render distance"),
    ("maxFps", "Max framerate"),
    ("guiScale", "GUI scale"),
    ("mipmapLevels", "Mipmap levels"),
    ("particles", "Particles"),
    ("gamma", "Brightness"),
    ("mouseSensitivity", "Mouse sensitivity"),
    ("invertYMouse", "Invert mouse"),
    ("enableVsync", "VSync"),
    ("fullscreen", "Fullscreen"),
    ("fancyGraphics", "Graphics"),
    ("bobView", "View bobbing"),
    ("entityShadows", "Entity shadows"),
    ("ao", "Smooth lighting"),
    ("renderClouds", "Clouds"),
    ("lang", "Language"),
    ("chatVisibility", "Chat"),
    ("chatOpacity", "Chat opacity"),
    ("chatScale", "Chat scale"),
    ("chatWidth", "Chat width"),
    ("chatHeightFocused", "Chat height (open)"),
    ("chatHeightUnfocused", "Chat height (closed)"),
    ("chatColors", "Chat colors"),
    ("chatLinks", "Chat links"),
    ("chatLinksPrompt", "Confirm links"),
    ("reducedDebugInfo", "Reduced debug info"),
    ("forceUnicodeFont", "Force Unicode font"),
    ("advancedItemTooltips", "Advanced tooltips"),
    ("allowBlockAlternatives", "Block alternatives"),
    ("modelPart_cape", "Skin: cape"),
    ("modelPart_jacket", "Skin: jacket"),
    ("modelPart_left_sleeve", "Skin: left sleeve"),
    ("modelPart_right_sleeve", "Skin: right sleeve"),
    ("modelPart_left_pants_leg", "Skin: left pants leg"),
    ("modelPart_right_pants_leg", "Skin: right pants leg"),
    ("modelPart_hat", "Skin: hat"),
    ("resourcePacks", "Resource pack order"),
];

const SOUND_LABELS: &[(&str, &str)] = &[
    ("master", "Master volume"),
    ("music", "Music"),
    ("record", "Jukebox/Note blocks"),
    ("weather", "Weather"),
    ("block", "Blocks"),
    ("hostile", "Hostile creatures"),
    ("neutral", "Friendly creatures"),
    ("player", "Players"),
    ("ambient", "Ambient/Environment"),
];

const VOLUME_STEP: f32 = 0.005;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Video,
    Controls,
    Sound,
    Packs,
    Servers,
    Mods,
    Hud,
}

impl Group {
    pub const ALL: [Self; 7] = [
        Self::Video,
        Self::Controls,
        Self::Sound,
        Self::Packs,
        Self::Servers,
        Self::Mods,
        Self::Hud,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ItemValue {
    Text {
        text: String,
        shown: String,
    },
    Switch {
        on: bool,
    },
    Number {
        number: f32,
    },
    Choice {
        index: usize,
        name: Option<&'static str>,
    },
    Key {
        codes: Vec<i32>,
    },
    Color {
        rgba: String,
    },
    Placement {
        x: f32,
        y: f32,
        scale: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    Option {
        key: String,
        value: String,
    },
    Enable {
        id: &'static str,
        on: bool,
    },
    Setting {
        id: &'static str,
        key: &'static str,
        value: SettingValue,
    },
    Place {
        id: &'static str,
        placement: Placement,
    },
    Crosshair {
        pixels: CrosshairPixels,
    },
    Sound {
        category: String,
        volume: f32,
    },
    Server(ServerImport),
    Pack {
        from: PathBuf,
        to: Vec<PathBuf>,
    },
}

impl Action {
    pub(crate) fn apply(&self, config: &mut ModConfig) {
        match self {
            Self::Option { .. } | Self::Sound { .. } | Self::Server(_) | Self::Pack { .. } => {}
            Self::Enable { id, on } => config.set_enabled(id, *on),
            Self::Setting { id, key, value } => {
                config.set_value(id, key, *value);
            }
            Self::Place { id, placement } => config.set_placement(id, Some(*placement)),
            Self::Crosshair { pixels } => config.set_crosshair_pixels(Some(*pixels)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanItem {
    pub id: String,
    pub group: Group,
    pub label: String,
    pub current: Option<ItemValue>,
    pub imported: ItemValue,
    pub selected: bool,
    pub unchanged: bool,
    pub best_effort: bool,
    #[serde(skip)]
    pub(crate) action: Action,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanGroup {
    pub group: Group,
    pub items: Vec<PlanItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportPlan {
    pub source: Client,
    pub label: &'static str,
    pub profile: Option<String>,
    pub minecraft_version: Option<String>,
    pub groups: Vec<PlanGroup>,
    pub unmapped: Vec<Unmapped>,
}

impl ImportPlan {
    pub fn items(&self) -> impl Iterator<Item = &PlanItem> {
        self.groups.iter().flat_map(|group| group.items.iter())
    }

    pub fn item(&self, id: &str) -> Option<&PlanItem> {
        self.items().find(|item| item.id == id)
    }

    pub fn set_selected(&mut self, id: &str, selected: bool) -> bool {
        match self
            .groups
            .iter_mut()
            .flat_map(|group| group.items.iter_mut())
            .find(|item| item.id == id)
        {
            Some(item) => {
                item.selected = selected;
                true
            }
            None => false,
        }
    }

    pub fn select_only<S: AsRef<str>>(&mut self, ids: &[S]) {
        for item in self
            .groups
            .iter_mut()
            .flat_map(|group| group.items.iter_mut())
        {
            item.selected = ids.iter().any(|id| id.as_ref() == item.id);
        }
    }

    pub fn pending(&self) -> impl Iterator<Item = &PlanItem> {
        self.items().filter(|item| item.selected && !item.unchanged)
    }
}

fn label_for(key: &str) -> String {
    LABELS
        .iter()
        .find(|(name, _)| *name == key)
        .map_or_else(|| key.to_string(), |(_, label)| (*label).to_string())
}

fn option_item_value(key: &str, value: &str) -> ItemValue {
    match value.trim().parse::<i32>() {
        Ok(code) if key.starts_with("key_") => ItemValue::Key {
            codes: if code == 0 { Vec::new() } else { vec![code] },
        },
        _ => ItemValue::Text {
            text: value.trim().to_string(),
            shown: option_shown(key, value.trim()),
        },
    }
}

fn percent(value: f32) -> i32 {
    (value * 100.0) as i32
}

fn option_shown(key: &str, value: &str) -> String {
    let number = value
        .parse::<f32>()
        .ok()
        .filter(|number| number.is_finite());
    match (key, number, value) {
        ("fov", Some(fov), _) => format!("{}°", fov as i32),
        ("renderDistance", Some(chunks), _) => format!("{} chunks", chunks as i32),
        ("gamma", Some(gamma), _) if gamma <= 0.0 => "Moody".into(),
        ("gamma", Some(gamma), _) if gamma >= 1.0 => "Bright".into(),
        ("gamma", Some(gamma), _) => format!("+{}%", percent(gamma)),
        ("mouseSensitivity", Some(sensitivity), _) => format!("{}%", percent(sensitivity * 2.0)),
        ("maxFps", Some(fps), _) if fps >= 260.0 => "Unlimited".into(),
        ("maxFps", Some(fps), _) => format!("{} FPS", fps as i32),
        ("guiScale", Some(scale), _) => match scale as i32 {
            1 => "Small",
            2 => "Normal",
            3 => "Large",
            _ => "Auto",
        }
        .into(),
        ("resourcePacks", _, _) => match serde_json::from_str::<Vec<String>>(value) {
            Ok(packs) if packs.is_empty() => "Default only".into(),
            Ok(packs) => packs.join(", "),
            Err(_) => value.to_string(),
        },
        ("fancyGraphics", _, "true") => "Fancy".into(),
        ("fancyGraphics", _, "false") => "Fast".into(),
        (_, _, "true") => "On".into(),
        (_, _, "false") => "Off".into(),
        (_, Some(number), _) => format!("{}", (number * 100.0).round() / 100.0),
        _ => value.to_string(),
    }
}

fn setting_item_value(value: SettingValue, kind: SettingKind) -> ItemValue {
    match value {
        SettingValue::Bool(on) => ItemValue::Switch { on },
        SettingValue::Number(number) => ItemValue::Number { number },
        SettingValue::Choice(index) => ItemValue::Choice {
            index,
            name: match kind {
                SettingKind::Choice { options, .. } => options.get(index).copied(),
                _ => None,
            },
        },
        SettingValue::Key(bind) => ItemValue::Key {
            codes: bind.codes().collect(),
        },
        SettingValue::Color(rgba) => ItemValue::Color {
            rgba: format_color(rgba),
        },
    }
}

fn crosshair_value(pixels: CrosshairPixels) -> ItemValue {
    let rows = pixels.rows();
    let lit: u32 = rows.iter().map(|row| row.count_ones()).sum();
    ItemValue::Text {
        text: rows.map(|row| row.to_string()).join(","),
        shown: format!("Drawing, {lit} pixels"),
    }
}

fn placement_value(placement: Placement) -> ItemValue {
    ItemValue::Placement {
        x: placement.x,
        y: placement.y,
        scale: placement.scale,
    }
}

fn option_items(report: &ImportReport, options: &str, items: &mut Vec<PlanItem>) {
    for line in &report.option_lines {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let current = option_value(options, key);
        let (id, group, label) = match key.strip_prefix("key_") {
            Some(action) => (format!("key:{action}"), Group::Controls, action.to_string()),
            None if CONTROL_OPTIONS.contains(&key) => {
                (format!("option:{key}"), Group::Controls, label_for(key))
            }
            None if key == "resourcePacks" => {
                (format!("option:{key}"), Group::Packs, label_for(key))
            }
            None => (format!("option:{key}"), Group::Video, label_for(key)),
        };
        items.push(PlanItem {
            id,
            group,
            label,
            current: current.map(|text| option_item_value(key, text)),
            imported: option_item_value(key, value),
            selected: true,
            unchanged: current.is_some_and(|text| same_value(text, value)),
            best_effort: false,
            action: Action::Option {
                key: key.to_string(),
                value: value.to_string(),
            },
        });
    }
}

fn volume_value(volume: f32) -> ItemValue {
    ItemValue::Text {
        text: volume.to_string(),
        shown: format!("{}%", (volume * 100.0).round() as i32),
    }
}

fn saved_items(report: &ImportReport, saved: &SavedFiles, items: &mut Vec<PlanItem>) {
    for (category, volume) in &report.sounds {
        let Some((_, label)) = SOUND_LABELS.iter().find(|(name, _)| name == category) else {
            continue;
        };
        let current = saved.volume(category);
        items.push(PlanItem {
            id: format!("sound:{category}"),
            group: Group::Sound,
            label: (*label).to_string(),
            current: Some(volume_value(current)),
            imported: volume_value(*volume),
            selected: true,
            unchanged: (current - volume).abs() < VOLUME_STEP,
            best_effort: false,
            action: Action::Sound {
                category: category.clone(),
                volume: *volume,
            },
        });
    }
    for server in &report.servers {
        let known = saved.knows_server(&server.address);
        items.push(PlanItem {
            id: format!("server:{}", server.address.to_ascii_lowercase()),
            group: Group::Servers,
            label: server.name.clone(),
            current: known.then(|| server_value(&server.address)),
            imported: server_value(&server.address),
            selected: true,
            unchanged: known,
            best_effort: false,
            action: Action::Server(server.clone()),
        });
    }
}

fn pack_items(report: &ImportReport, items: &mut Vec<PlanItem>) {
    for pack in &report.packs {
        let targets = report.pack_dirs.targets(pack);
        if targets.is_empty() {
            continue;
        }
        let to: Vec<PathBuf> = targets.into_iter().filter(|path| !path.exists()).collect();
        let text = |shown: &str| ItemValue::Text {
            text: pack.name.clone(),
            shown: shown.to_string(),
        };
        items.push(PlanItem {
            id: format!("pack:{}", pack.name),
            group: Group::Packs,
            label: pack.name.clone(),
            current: to.is_empty().then(|| text("Installed")),
            imported: text("Copy"),
            selected: true,
            unchanged: to.is_empty(),
            best_effort: false,
            action: Action::Pack {
                from: pack.from.clone(),
                to,
            },
        });
    }
}

fn server_value(address: &str) -> ItemValue {
    ItemValue::Text {
        text: address.to_string(),
        shown: address.to_string(),
    }
}

fn mod_item(
    config: &ModConfig,
    id: String,
    group: Group,
    label: String,
    action: Action,
    read: impl Fn(&ModConfig) -> Option<ItemValue>,
) -> Option<PlanItem> {
    let mut probe = config.clone();
    action.apply(&mut probe);
    let imported = read(&probe)?;
    Some(PlanItem {
        id,
        group,
        label,
        current: read(config),
        imported,
        selected: true,
        unchanged: probe == *config,
        best_effort: matches!(action, Action::Place { .. }),
        action,
    })
}

fn mod_items(report: &ImportReport, config: &ModConfig, items: &mut Vec<PlanItem>) {
    for change in &report.mod_changes {
        let Some(info) = mako_mods::find(change.id) else {
            continue;
        };
        let id = info.id;
        if let Some(on) = change.enabled {
            items.extend(mod_item(
                config,
                format!("mod:{id}"),
                Group::Mods,
                info.name.to_string(),
                Action::Enable { id, on },
                |config| {
                    Some(ItemValue::Switch {
                        on: config.enabled(id),
                    })
                },
            ));
        }
        for &(key, value) in &change.settings {
            let Some((_, def)) = info.setting(key) else {
                continue;
            };
            if !config.clone().set_value(id, key, value) {
                continue;
            }
            let group = if matches!(value, SettingValue::Key(_)) {
                Group::Controls
            } else {
                Group::Mods
            };
            items.extend(mod_item(
                config,
                format!("mod:{id}:{key}"),
                group,
                format!("{}: {}", info.name, def.label),
                Action::Setting { id, key, value },
                |config| {
                    config
                        .value(id, key)
                        .map(|value| setting_item_value(value, def.kind))
                },
            ));
        }
        if let Some(pixels) = change.crosshair {
            items.extend(mod_item(
                config,
                format!("mod:{id}:pixels"),
                Group::Mods,
                format!("{}: Drawing", info.name),
                Action::Crosshair { pixels },
                |config| config.crosshair_pixels().map(crosshair_value),
            ));
        }
        if let Some(placement) = change.placement
            && info.hud.is_some()
        {
            items.extend(mod_item(
                config,
                format!("hud:{id}"),
                Group::Hud,
                info.name.to_string(),
                Action::Place { id, placement },
                |config| config.placement(id).map(placement_value),
            ));
        }
    }
}

pub(crate) fn build(
    report: &ImportReport,
    options: &str,
    config: &ModConfig,
    saved: &SavedFiles,
) -> ImportPlan {
    let mut items = Vec::new();
    option_items(report, options, &mut items);
    saved_items(report, saved, &mut items);
    pack_items(report, &mut items);
    mod_items(report, config, &mut items);
    let groups = Group::ALL
        .into_iter()
        .map(|group| PlanGroup {
            group,
            items: items
                .iter()
                .filter(|item| item.group == group)
                .cloned()
                .collect(),
        })
        .filter(|group| !group.items.is_empty())
        .collect();
    ImportPlan {
        source: report.client,
        label: report.client.name(),
        profile: report.profile.clone(),
        minecraft_version: report.minecraft_version.clone(),
        groups,
        unmapped: report.unmapped.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_values_read_like_the_game() {
        let cases = [
            ("fov", "95.0", "95°"),
            ("renderDistance", "8", "8 chunks"),
            ("gamma", "0.0", "Moody"),
            ("gamma", "1.0", "Bright"),
            ("gamma", "0.5", "+50%"),
            ("mouseSensitivity", "0.5", "100%"),
            ("maxFps", "260", "Unlimited"),
            ("maxFps", "144", "144 FPS"),
            ("guiScale", "0", "Auto"),
            ("fancyGraphics", "false", "Fast"),
            ("bobView", "true", "On"),
            ("chatOpacity", "0.123", "0.12"),
            ("lang", "en_US", "en_US"),
        ];
        for (key, value, shown) in cases {
            assert_eq!(option_shown(key, value), shown, "{key}");
        }
    }

    #[test]
    fn choices_carry_the_option_name() {
        let kind = SettingKind::Choice {
            options: &["Compass", "Degrees"],
            default: 0,
        };
        assert_eq!(
            setting_item_value(SettingValue::Choice(1), kind),
            ItemValue::Choice {
                index: 1,
                name: Some("Degrees")
            }
        );
        assert_eq!(
            setting_item_value(SettingValue::Choice(5), kind),
            ItemValue::Choice {
                index: 5,
                name: None
            }
        );
    }
}
