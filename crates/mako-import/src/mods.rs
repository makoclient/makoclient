use mako_mods::{Placement, SettingValue};
use serde_json::{Map, Value};

use crate::hud::{self, Screen, Spot};
use crate::report::{ModChange, Reason, Unmapped, note};

const DAY_TICKS: f32 = 24_000.0;
const CUSTOM_TIME: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawMod {
    pub id: String,
    pub enabled: Option<bool>,
    pub anchor: Option<String>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub scale: Option<f32>,
    pub options: Map<String, Value>,
    pub children: Vec<RawMod>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Column {
    Lunar,
    Dawn,
}

struct Row {
    mako: &'static str,
    lunar: &'static [&'static str],
    dawn: &'static [&'static str],
}

const fn row(
    mako: &'static str,
    lunar: &'static [&'static str],
    dawn: &'static [&'static str],
) -> Row {
    Row { mako, lunar, dawn }
}

const ARMOR_BOOTS: &str = "ARMORSTATUS_BOOTS_CHILD";
const ARMOR_HELMET: &str = "ARMORSTATUS_HELMET_CHILD";

const CHILD_SPOTS: &[(&str, &str)] = &[
    (mako_mods::PING, "PING_HUD"),
    (mako_mods::TOGGLE_SPRINT, "TOGGLE_SNEAK_HUD_CHILD"),
    (mako_mods::TOGGLE_SNEAK, "TOGGLE_SNEAK_HUD_CHILD"),
];

#[derive(Clone, Copy)]
enum Conv {
    Flag,
    InvertedFlag,
    Number,
    Argb,
    Time,
}

struct OptionRow {
    lunar: &'static str,
    option: &'static str,
    mako: &'static str,
    conv: Conv,
}

const fn opt(
    lunar: &'static str,
    option: &'static str,
    mako: &'static str,
    conv: Conv,
) -> OptionRow {
    OptionRow {
        lunar,
        option,
        mako,
        conv,
    }
}

const OPTIONS: &[OptionRow] = &[
    opt("*", "background", "background", Conv::Flag),
    opt("*", "backgroundColor", "background_color", Conv::Argb),
    opt("CPS", "rightClick", "right", Conv::Flag),
    opt("COORDINATES", "showDirection", "facing", Conv::Flag),
    opt("CROSSHAIR", "crosshairOutline", "outline", Conv::Flag),
    opt("BLOCK_OUTLINE", "blockOutlineColor", "color", Conv::Argb),
    opt(
        "BLOCK_OUTLINE",
        "blockOutlineWidth",
        "thickness",
        Conv::Number,
    ),
    opt("TIME_CHANGER", "timeChangerTime", "custom_time", Conv::Time),
    opt(
        "POTION_EFFECTS",
        "excludePerm",
        "hide_permanent",
        Conv::Flag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeSpeed",
        "effect_speed",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeSlowness",
        "effect_slowness",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeHaste",
        "effect_haste",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeMiningFatigue",
        "effect_mining_fatigue",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeStrength",
        "effect_strength",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeInstantHealth",
        "effect_instant_health",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeInstantDamage",
        "effect_instant_damage",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeJumpBoost",
        "effect_jump_boost",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeNausea",
        "effect_nausea",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeRegeneration",
        "effect_regeneration",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeRegen",
        "effect_regeneration",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeResistance",
        "effect_resistance",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeFireRes",
        "effect_fire_resistance",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeWaterBreathing",
        "effect_water_breathing",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeInvis",
        "effect_invisibility",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeBlindness",
        "effect_blindness",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeNightVision",
        "effect_night_vision",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeHunger",
        "effect_hunger",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeWeakness",
        "effect_weakness",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludePoison",
        "effect_poison",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeWither",
        "effect_wither",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeHealthBoost",
        "effect_health_boost",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeAbsorption",
        "effect_absorption",
        Conv::InvertedFlag,
    ),
    opt(
        "POTION_EFFECTS",
        "excludeSaturation",
        "effect_saturation",
        Conv::InvertedFlag,
    ),
];

const ROWS: &[Row] = &[
    row(mako_mods::FPS, &["FPS"], &["fps"]),
    row(mako_mods::CPS, &["CPS"], &["cps"]),
    row(mako_mods::KEYSTROKES, &["KEYSTROKES"], &["keystrokes"]),
    row(mako_mods::PING, &["PING"], &["ping"]),
    row(mako_mods::DIRECTION, &["DIRECTION_HUD"], &["direction"]),
    row(mako_mods::ARMOR_STATUS, &["ARMORSTATUS"], &["armorStatus"]),
    row(
        mako_mods::POTION_STATUS,
        &["POTION_EFFECTS"],
        &["potionEffects"],
    ),
    row(mako_mods::COORDINATES, &["COORDINATES"], &["coordinates"]),
    row(
        mako_mods::TOGGLE_SPRINT,
        &["TOGGLE_SNEAK"],
        &["toggleSprint"],
    ),
    row(mako_mods::TOGGLE_SNEAK, &["TOGGLE_SNEAK"], &[]),
    row(mako_mods::FREELOOK, &["FREELOOK"], &[]),
    row(mako_mods::CUSTOM_CROSSHAIR, &["CROSSHAIR"], &["crosshair"]),
    row(mako_mods::ZOOM, &["ZOOM"], &["zoom"]),
    row(mako_mods::ITEM_COUNTER, &["ITEM_COUNTER"], &["itemCounter"]),
    row(mako_mods::PLAYTIME, &["PLAYTIME"], &["playtime"]),
    row(mako_mods::DAY_COUNTER, &["DAY_COUNTER"], &[]),
    row(mako_mods::STOPWATCH, &["STOPWATCH"], &["stopwatch1"]),
    row(mako_mods::RECONNECT, &[], &["reconnect"]),
    row(mako_mods::COMBO, &["COMBO"], &["comboDisplay"]),
    row(mako_mods::CLOCK, &["CLOCK"], &["time"]),
    row(
        mako_mods::SERVER_ADDRESS,
        &["SERVER_ADDRESS"],
        &["serverAddress"],
    ),
    row(mako_mods::MEMORY, &["MEMORY"], &[]),
    row(mako_mods::HURT_CAM, &["HURT_CAM"], &[]),
    row(
        mako_mods::BLOCK_OUTLINE,
        &["BLOCK_OUTLINE"],
        &["blockOverlay"],
    ),
    row(mako_mods::FOV_CHANGER, &["FOV"], &["fovChanger"]),
    row(mako_mods::HIT_COLOUR, &["HIT_COLOR"], &[]),
    row(mako_mods::NICK_HIDER, &["NICK_HIDER"], &["nickHider"]),
    row(mako_mods::COOLDOWNS, &["COOLDOWNS"], &[]),
    row(
        mako_mods::GLINT_COLOR,
        &["GLINT_COLORIZER", "SHINY_POTS"],
        &["glint"],
    ),
    row(mako_mods::MOTION_BLUR, &["MOTION_BLUR"], &["motionBlur"]),
    row(
        mako_mods::OLD_ANIMATIONS,
        &["ONE_SEVEN_VISUALS"],
        &["animations"],
    ),
    row(mako_mods::TNT_COUNTDOWN, &["TNT_COUNTDOWN"], &["tnttimer"]),
    row(
        mako_mods::ENVIRONMENT,
        &["TIME_CHANGER", "WEATHER_CHANGER"],
        &["timeChanger", "weatherchanger"],
    ),
];

const FORBIDDEN_LUNAR: &[&str] = &["REACH_DISPLAY", "MINIMAP"];
const FORBIDDEN_DAWN: &[&str] = &["reachDisplay", "minimap"];

const CHECK_LUNAR: &[(&str, &str)] = &[
    ("LIGHTING", mako_mods::FULLBRIGHT),
    ("NAMETAG", mako_mods::HEALTH_INDICATOR),
    ("HITBOX", mako_mods::HITBOX),
];
const CHECK_DAWN: &[(&str, &str)] = &[
    ("toggleSprint", mako_mods::TOGGLE_SNEAK),
    ("perspective", mako_mods::FREELOOK),
    ("systemresources", mako_mods::MEMORY),
    ("hitindicator", mako_mods::HIT_COLOUR),
    ("damageIndicator", mako_mods::HEALTH_INDICATOR),
    ("brightness", mako_mods::FULLBRIGHT),
    ("hitbox", mako_mods::HITBOX),
];

fn spot_of(raw: &RawMod) -> Option<Spot> {
    Some(Spot::new(
        raw.anchor.as_deref()?,
        raw.x.unwrap_or(0.0),
        raw.y.unwrap_or(0.0),
    ))
}

fn child_of<'a>(mako: &str, raw: &'a RawMod) -> Option<&'a RawMod> {
    let find = |name: &str| raw.children.iter().find(|child| child.id == name);
    if mako == mako_mods::ARMOR_STATUS {
        return find(ARMOR_BOOTS)
            .filter(|boots| boots.anchor.as_deref().is_some_and(hud::anchors_bottom))
            .or_else(|| find(ARMOR_HELMET));
    }
    let &(_, name) = CHILD_SPOTS.iter().find(|(id, _)| *id == mako)?;
    find(name)
}

fn placement_of(mako: &str, raw: &RawMod, screen: Screen) -> Option<Placement> {
    let holder = if spot_of(raw).is_none() {
        child_of(mako, raw)?
    } else {
        raw
    };
    let mut spot = spot_of(holder)?;
    if mako == mako_mods::TOGGLE_SNEAK {
        spot = spot.stacked_below();
    }
    hud::placement(mako, &spot, holder.scale.or(raw.scale), screen)
}

fn flag_of(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(on) => Some(*on),
        Value::String(text) => match text.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn number_of(value: &Value) -> Option<f32> {
    let number = match value {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    Some(number as f32).filter(|n| n.is_finite())
}

fn rgba_of(value: &Value) -> Option<u32> {
    if value.get("chroma").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let argb = value.get("value")?.as_i64()? as i32 as u32;
    Some(argb.rotate_left(8))
}

fn settings_of(mako: &'static str, raw: &RawMod) -> Vec<(&'static str, SettingValue)> {
    let Some(info) = mako_mods::find(mako) else {
        return Vec::new();
    };
    let child = child_of(mako, raw);
    let mut settings = Vec::new();
    for row in OPTIONS
        .iter()
        .filter(|row| row.lunar == "*" || row.lunar == raw.id)
    {
        let Some(value) = child
            .and_then(|child| child.options.get(row.option))
            .or_else(|| raw.options.get(row.option))
        else {
            continue;
        };
        if info.setting(row.mako).is_none() {
            continue;
        }
        match row.conv {
            Conv::Flag => {
                settings.extend(flag_of(value).map(|on| (row.mako, SettingValue::Bool(on))))
            }
            Conv::InvertedFlag => {
                settings.extend(flag_of(value).map(|on| (row.mako, SettingValue::Bool(!on))))
            }
            Conv::Number => {
                settings.extend(number_of(value).map(|n| (row.mako, SettingValue::Number(n))));
            }
            Conv::Argb => {
                settings.extend(rgba_of(value).map(|c| (row.mako, SettingValue::Color(c))))
            }
            Conv::Time => {
                if let (Some(time), Some(true)) = (number_of(value), raw.enabled) {
                    settings.push(("time", SettingValue::Choice(CUSTOM_TIME)));
                    settings.push((row.mako, SettingValue::Number(time.rem_euclid(DAY_TICKS))));
                }
            }
        }
    }
    settings
}

pub(crate) fn map_mods(
    raws: &[RawMod],
    column: Column,
    screen: Screen,
) -> (Vec<ModChange>, Vec<Unmapped>) {
    let mut changes = Vec::new();
    let mut unmapped = Vec::new();
    let mut used = vec![false; raws.len()];
    for row in ROWS {
        let ids = match column {
            Column::Lunar => row.lunar,
            Column::Dawn => row.dawn,
        };
        let mut matched = Vec::new();
        for (index, raw) in raws.iter().enumerate() {
            if ids.contains(&raw.id.as_str()) {
                used[index] = true;
                matched.push(raw);
            }
        }
        if matched.is_empty() {
            continue;
        }
        let Some(info) = mako_mods::find(row.mako) else {
            unmapped.extend(
                matched
                    .iter()
                    .filter(|raw| raw.enabled == Some(true))
                    .map(|raw| note(&raw.id, Reason::NoMakoMod)),
            );
            continue;
        };
        let enabled = matched
            .iter()
            .filter_map(|raw| raw.enabled)
            .reduce(|a, b| a || b);
        let placement = if info.hud.is_some() {
            matched
                .iter()
                .find_map(|raw| placement_of(row.mako, raw, screen))
        } else {
            None
        };
        let mut settings: Vec<(&'static str, SettingValue)> = Vec::new();
        if column == Column::Lunar {
            for (key, value) in matched.iter().flat_map(|raw| settings_of(row.mako, raw)) {
                if !settings.iter().any(|(known, _)| *known == key) {
                    settings.push((key, value));
                }
            }
        }
        if enabled.is_some() || placement.is_some() || !settings.is_empty() {
            changes.push(ModChange {
                id: row.mako,
                enabled,
                placement,
                crosshair: None,
                settings,
            });
        }
    }
    let (forbidden, check) = match column {
        Column::Lunar => (FORBIDDEN_LUNAR, CHECK_LUNAR),
        Column::Dawn => (FORBIDDEN_DAWN, CHECK_DAWN),
    };
    for (index, raw) in raws.iter().enumerate() {
        if raw.enabled != Some(true) {
            continue;
        }
        if forbidden.contains(&raw.id.as_str()) {
            unmapped.push(note(&raw.id, Reason::NotAllowed));
        } else if let Some((_, mako)) = check.iter().find(|(id, _)| *id == raw.id.as_str()) {
            unmapped.push(note(&raw.id, Reason::NeedsCheck(mako)));
        } else if !used[index] && !raw.id.ends_with("_CHILD") {
            unmapped.push(note(&raw.id, Reason::NoMakoMod));
        }
    }
    (changes, unmapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mapped_mako_id_exists_in_the_catalog_or_is_listed_as_missing() {
        for row in ROWS {
            assert!(
                mako_mods::BUILTIN.iter().any(|m| m.id == row.mako)
                    || matches!(row.mako, mako_mods::RECONNECT | mako_mods::HURT_CAM),
                "{}",
                row.mako
            );
        }
    }

    #[test]
    fn dangerous_mods_have_no_row() {
        for row in ROWS {
            for id in row.lunar.iter().chain(row.dawn) {
                let lower = id.to_ascii_lowercase();
                assert!(
                    !lower.contains("reach")
                        && !lower.contains("hitbox")
                        && !lower.contains("minimap"),
                    "{id}"
                );
            }
        }
    }
}
