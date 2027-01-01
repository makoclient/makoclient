use crate::{ModConfig, POTION_STATUS, SettingValue};

pub const POTION_EFFECT_PREFIX: &str = "effect_";

pub const LEGACY_POTION_EFFECT_KEYS: [&str; 23] = [
    "effect_speed",
    "effect_slowness",
    "effect_haste",
    "effect_mining_fatigue",
    "effect_strength",
    "effect_instant_health",
    "effect_instant_damage",
    "effect_jump_boost",
    "effect_nausea",
    "effect_regeneration",
    "effect_resistance",
    "effect_fire_resistance",
    "effect_water_breathing",
    "effect_invisibility",
    "effect_blindness",
    "effect_night_vision",
    "effect_hunger",
    "effect_weakness",
    "effect_poison",
    "effect_wither",
    "effect_health_boost",
    "effect_absorption",
    "effect_saturation",
];

pub const MODERN_POTION_EFFECT_KEYS: [&str; 16] = [
    "effect_levitation",
    "effect_glowing",
    "effect_luck",
    "effect_unluck",
    "effect_slow_falling",
    "effect_conduit_power",
    "effect_dolphins_grace",
    "effect_bad_omen",
    "effect_hero_of_the_village",
    "effect_darkness",
    "effect_trial_omen",
    "effect_raid_omen",
    "effect_wind_charged",
    "effect_weaving",
    "effect_oozing",
    "effect_infested",
];

pub fn potion_effect_key(id: u8) -> Option<&'static str> {
    usize::from(id)
        .checked_sub(1)
        .and_then(|idx| LEGACY_POTION_EFFECT_KEYS.get(idx).copied())
}

pub fn modern_potion_effect_key(lang_key: &str) -> Option<&'static str> {
    let short = lang_key.strip_prefix("effect.minecraft.")?;
    MODERN_POTION_EFFECT_KEYS
        .iter()
        .copied()
        .find(|key| key.strip_prefix(POTION_EFFECT_PREFIX) == Some(short))
}

pub fn is_potion_effect_key(key: &str) -> bool {
    key.starts_with(POTION_EFFECT_PREFIX)
}

pub fn is_modern_potion_effect_key(key: &str) -> bool {
    MODERN_POTION_EFFECT_KEYS.contains(&key)
}

pub fn potion_shown(config: &ModConfig, id: u8, lang_key: Option<&str>, permanent: bool) -> bool {
    if permanent && config.flag(POTION_STATUS, "hide_permanent") {
        return false;
    }
    let key = potion_effect_key(id).or_else(|| lang_key.and_then(modern_potion_effect_key));
    match key {
        Some(key) => config.flag(POTION_STATUS, key),
        None => true,
    }
}

pub fn set_all_potion_effects(config: &mut ModConfig, include_modern: bool, shown: bool) {
    for key in LEGACY_POTION_EFFECT_KEYS {
        config.set_value(POTION_STATUS, key, SettingValue::Bool(shown));
    }
    if include_modern {
        for key in MODERN_POTION_EFFECT_KEYS {
            config.set_value(POTION_STATUS, key, SettingValue::Bool(shown));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_key_exists_in_potion_status_settings() {
        let info = crate::find(POTION_STATUS).expect("potion_status mod exists");
        for key in LEGACY_POTION_EFFECT_KEYS
            .into_iter()
            .chain(MODERN_POTION_EFFECT_KEYS)
        {
            assert!(is_potion_effect_key(key), "{key}");
            assert!(info.setting(key).is_some(), "missing setting {key}");
        }
        assert_eq!(potion_effect_key(0), None);
        assert_eq!(potion_effect_key(1), Some("effect_speed"));
        assert_eq!(potion_effect_key(23), Some("effect_saturation"));
        assert_eq!(potion_effect_key(24), None);
        assert_eq!(
            modern_potion_effect_key("effect.minecraft.slow_falling"),
            Some("effect_slow_falling")
        );
        assert_eq!(modern_potion_effect_key("effect.minecraft.unknown"), None);
    }

    #[test]
    fn potion_shown_respects_individual_and_permanent_filters() {
        let mut config = ModConfig::default();
        assert!(potion_shown(&config, 1, None, false));
        assert!(potion_shown(&config, 1, None, true));
        assert!(potion_shown(
            &config,
            0,
            Some("effect.minecraft.slow_falling"),
            false
        ));

        config.set_value(POTION_STATUS, "hide_permanent", SettingValue::Bool(true));
        assert!(!potion_shown(&config, 1, None, true));
        assert!(potion_shown(&config, 1, None, false));

        set_all_potion_effects(&mut config, false, false);
        assert!(!potion_shown(&config, 1, None, false));
        assert!(!potion_shown(&config, 12, None, false));
        assert!(potion_shown(
            &config,
            0,
            Some("effect.minecraft.slow_falling"),
            false
        ));

        config.set_value(POTION_STATUS, "effect_speed", SettingValue::Bool(true));
        assert!(potion_shown(&config, 1, None, false));
        assert!(!potion_shown(&config, 5, None, false));

        set_all_potion_effects(&mut config, true, false);
        assert!(!potion_shown(
            &config,
            0,
            Some("effect.minecraft.slow_falling"),
            false
        ));
        set_all_potion_effects(&mut config, true, true);
        assert!(potion_shown(&config, 5, None, false));
        assert!(potion_shown(
            &config,
            0,
            Some("effect.minecraft.slow_falling"),
            false
        ));
    }
}
