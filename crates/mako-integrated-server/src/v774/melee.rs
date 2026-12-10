//! Player melee damage from the Minecraft Wiki: base attack damage and attack
//! speed per weapon, the attack cooldown scale and critical hits.

pub const HAND_DAMAGE: f32 = 1.0;
pub const HAND_SPEED: f32 = 4.0;
pub const CRIT_MULTIPLIER: f32 = 1.5;
/// A cooldown scale above this counts as fully charged (needed for crits).
pub const CHARGED: f32 = 0.9;
pub const KNOCKBACK: f64 = 0.4;
pub const STRONG_SOUND: &str = "minecraft:entity.player.attack.strong";
pub const WEAK_SOUND: &str = "minecraft:entity.player.attack.weak";

const TICKS_PER_SECOND: f32 = 20.0;
const CHARGE_OFFSET: f32 = 0.5;
const MIN_SCALE_DAMAGE: f32 = 0.2;

/// Attack damage and attack speed of an item held in the main hand, `(1, 4)`
/// for anything that is not a weapon or tool.
pub fn weapon_stats(item: &str) -> (f32, f32) {
    let short = item.strip_prefix("minecraft:").unwrap_or(item);
    let Some((material, tool)) = short.rsplit_once('_') else {
        return match short {
            "trident" => (9.0, 1.1),
            "mace" => (6.0, 0.6),
            _ => (HAND_DAMAGE, HAND_SPEED),
        };
    };
    let tier = |wood: f32, stone: f32, iron: f32, diamond: f32, netherite: f32| match material {
        "wooden" | "golden" => Some(wood),
        "stone" => Some(stone),
        "iron" => Some(iron),
        "diamond" => Some(diamond),
        "netherite" => Some(netherite),
        _ => None,
    };
    let stats = match tool {
        "sword" => tier(4.0, 5.0, 6.0, 7.0, 8.0).map(|damage| (damage, 1.6)),
        "axe" => tier(7.0, 9.0, 9.0, 9.0, 10.0).zip(match material {
            "wooden" | "stone" => Some(0.8),
            "iron" => Some(0.9),
            _ => Some(1.0),
        }),
        "pickaxe" => tier(2.0, 3.0, 4.0, 5.0, 6.0).map(|damage| (damage, 1.2)),
        "shovel" => tier(2.5, 3.5, 4.5, 5.5, 6.5).map(|damage| (damage, 1.0)),
        "hoe" => tier(1.0, 1.0, 1.0, 1.0, 1.0).zip(match material {
            "wooden" | "golden" => Some(1.0),
            "stone" => Some(2.0),
            "iron" => Some(3.0),
            _ => Some(4.0),
        }),
        _ => None,
    };
    stats.unwrap_or((HAND_DAMAGE, HAND_SPEED))
}

/// How charged the next hit is, `0..=1`, after `ticks` since the last swing
/// with a weapon of attack speed `speed`.
pub fn charge_scale(ticks: u64, speed: f32) -> f32 {
    ((ticks as f32 + CHARGE_OFFSET) / (TICKS_PER_SECOND / speed)).clamp(0.0, 1.0)
}

/// The damage of a hit: a weak swing loses up to 80 percent, a critical hit
/// (fully charged, falling) deals one and a half times.
pub fn hit_damage(base: f32, scale: f32, critical: bool) -> f32 {
    let mut damage = base * (MIN_SCALE_DAMAGE + scale * scale * (1.0 - MIN_SCALE_DAMAGE));
    if critical {
        damage *= CRIT_MULTIPLIER;
    }
    damage
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weapons_have_their_wiki_damage_and_speed() {
        assert_eq!(weapon_stats("minecraft:diamond_sword"), (7.0, 1.6));
        assert_eq!(weapon_stats("minecraft:wooden_sword"), (4.0, 1.6));
        assert_eq!(weapon_stats("minecraft:golden_sword"), (4.0, 1.6));
        assert_eq!(weapon_stats("minecraft:iron_axe"), (9.0, 0.9));
        assert_eq!(weapon_stats("minecraft:netherite_axe"), (10.0, 1.0));
        assert_eq!(weapon_stats("minecraft:stone_pickaxe"), (3.0, 1.2));
        assert_eq!(weapon_stats("minecraft:iron_shovel"), (4.5, 1.0));
        assert_eq!(weapon_stats("minecraft:iron_hoe"), (1.0, 3.0));
        assert_eq!(weapon_stats("minecraft:trident"), (9.0, 1.1));
    }

    #[test]
    fn other_items_hit_like_a_hand() {
        for name in [
            "minecraft:dirt",
            "minecraft:stick",
            "minecraft:diamond",
            "minecraft:oak_planks",
            "minecraft:iron_ingot",
        ] {
            assert_eq!(weapon_stats(name), (HAND_DAMAGE, HAND_SPEED), "{name}");
        }
    }

    #[test]
    fn the_charge_grows_with_the_cooldown_and_saturates() {
        assert!(charge_scale(0, 1.6) < 0.1);
        let half = charge_scale(6, 1.6);
        assert!(half > 0.4 && half < 0.6, "{half}");
        assert_eq!(charge_scale(13, 1.6), 1.0);
        assert_eq!(charge_scale(1000, 0.8), 1.0);
        assert!(charge_scale(10, 0.8) < 0.5);
    }

    #[test]
    fn weak_hits_lose_damage_and_crits_multiply() {
        assert_eq!(hit_damage(7.0, 1.0, false), 7.0);
        assert_eq!(hit_damage(7.0, 1.0, true), 10.5);
        let weak = hit_damage(7.0, 0.0, false);
        assert!((weak - 1.4).abs() < 1.0e-6);
    }
}
