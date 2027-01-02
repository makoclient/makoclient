//! What mobs leave behind. What Looting adds comes from the game's loot tables and was compared
//! with 19,800 killed zombies (`1.21.11-mob-gear`, Oracle run 52335942700).

use mako_protocol::v774::slot::Slot;
use mako_world_v774::ItemRegistry;

use super::super::items::{ItemDrop, Rng};
use super::orbs::{MAX_ORBS, Orb};
use super::{Mob, MobKind, MobOutput, Mobs, PendingLoot, gear, jockey};

/// Looting's number in the real client's list of enchantments.
pub const ENCHANTMENT: i32 = 18;
/// The highest level it has in survival.
pub const MOST: i32 = 3;

/// A count from `low` to `high`, and for each level of Looting up to one more.
pub fn count(low: i32, high: i32, looting: i32, rng: &mut Rng) -> i32 {
    let count = low + (rng.unit() * f64::from(high - low + 1)) as i32;
    let more = if looting > 0 {
        (rng.unit() * f64::from(looting)).round() as i32
    } else {
        0
    };
    count.min(high) + more
}

/// The chance of a zombie's iron ingot, carrot or potato.
pub fn rare_chance(looting: i32) -> f64 {
    match looting {
        ..=0 => 0.025,
        level => 0.035 + 0.01 * f64::from(level - 1),
    }
}

/// A kill counts as the player's this long after their last hit.
const PLAYER_KILL_TICKS: u32 = 100;
const BABY_ZOMBIE_EXPERIENCE: i32 = 12;

impl Mobs {
    pub(super) fn drop_loot(&mut self, mob: &Mob, out: &mut MobOutput) {
        if mob.farm.is_baby() && !mob.kind.hostile() {
            return;
        }
        let mut rng = Rng::new(mob.id as u64 ^ self.ticks.rotate_left(17));
        let by_player = mob
            .player_hit
            .is_some_and(|hit| mob.age.saturating_sub(hit) <= PLAYER_KILL_TICKS);
        let at = [mob.position[0], mob.position[1] + 0.3, mob.position[2]];
        let mut count_of = 1;
        let rare = match mob.kind {
            MobKind::Zombie if by_player && rng.unit() < rare_chance(mob.looting) => {
                let pick = ((rng.unit() * 3.0) as usize).min(2);
                Some(
                    [
                        "minecraft:iron_ingot",
                        "minecraft:carrot",
                        "minecraft:potato",
                    ][pick],
                )
            }
            MobKind::Spider if by_player => {
                count_of = count(-1, 1, mob.looting, &mut rng);
                (count_of > 0).then_some("minecraft:spider_eye")
            }
            _ => None,
        };
        if let Some(name) = rare {
            self.pending_loot.push(PendingLoot {
                name: name.to_string(),
                count: count_of,
                position: at,
            });
        }
        for (name, low, high) in mob.kind.loot() {
            let name = match *name {
                "minecraft:white_wool" if mob.farm.sheared => continue,
                "minecraft:white_wool" => mob.farm.wool(),
                "minecraft:porkchop" if mob.burning > 0 => "minecraft:cooked_porkchop",
                "minecraft:beef" if mob.burning > 0 => "minecraft:cooked_beef",
                "minecraft:mutton" if mob.burning > 0 => "minecraft:cooked_mutton",
                "minecraft:chicken" if mob.burning > 0 => "minecraft:cooked_chicken",
                other => other,
            };
            let looting = if low == high && mob.kind == MobKind::Sheep {
                0
            } else {
                mob.looting
            };
            let count = count(*low, *high, looting, &mut rng);
            if count <= 0 {
                continue;
            }
            self.pending_loot.push(PendingLoot {
                name: name.to_string(),
                count,
                position: at,
            });
        }
        if !by_player {
            return;
        }
        if mob.jockey.steed.is_some() {
            self.pending_loot.push(PendingLoot {
                name: jockey::DISC.to_string(),
                count: 1,
                position: at,
            });
        }
        let mut value = if mob.kind.hostile() && mob.farm.is_baby() {
            BABY_ZOMBIE_EXPERIENCE
        } else if mob.jockey.ridden {
            jockey::EXPERIENCE
        } else {
            mob.kind.experience(&mut rng)
        };
        if let Some(gear) = &mob.gear {
            let (dropped, experience) = gear.drops(mob.looting, &mut rng);
            value += experience;
            let dropped = dropped.into_iter().map(|piece| (piece, at));
            self.pending_gear.extend(dropped);
        }
        let orb = Orb {
            id: self.allocate(),
            position: [mob.position[0], mob.position[1] + 0.25, mob.position[2]],
            velocity: [rng.spread(0.05), 0.1, rng.spread(0.05)],
            value,
            age: 0,
            sent: [mob.position[0], mob.position[1] + 0.25, mob.position[2]],
        };
        if self.orbs.len() < MAX_ORBS {
            out.broadcast.extend(orb.spawn_payloads(&self.entity_ids));
            self.orbs.push(orb);
        }
    }

    pub(super) fn flush_loot(&mut self, items: &ItemRegistry, out: &mut MobOutput) {
        let pending = std::mem::take(&mut self.pending_loot);
        for loot in pending {
            let Some(item) = items.index(&loot.name) else {
                continue;
            };
            let velocity = [self.rng().spread(0.1), 0.2, self.rng().spread(0.1)];
            out.drops.push(ItemDrop {
                stack: Slot {
                    count: loot.count,
                    item_id: i32::from(item),
                    added: Vec::new(),
                    removed: Vec::new(),
                },
                position: loot.position,
                velocity,
                pickup_delay: super::super::items::BLOCK_PICKUP_DELAY,
            });
        }
        for (mut stack, position) in std::mem::take(&mut self.pending_gear) {
            gear::wear(&mut stack, items, self.rng());
            let velocity = [self.rng().spread(0.1), 0.2, self.rng().spread(0.1)];
            out.drops.push(ItemDrop {
                stack,
                position,
                velocity,
                pickup_delay: super::super::items::BLOCK_PICKUP_DELAY,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    /// 19,800 zombies killed with Looting 0 to 3 by the real server: how much flesh they left and
    /// how often something rare.
    #[test]
    fn looting_adds_as_much_as_on_the_real_server() -> Result<(), Box<dyn Error>> {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mako-difftest/traces/1.21.11-mob-gear/table.json"
        );
        let table: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        let mut rng = Rng::new(5);
        let rows = table["loot"].as_array().ok_or("loot")?;
        assert_eq!(rows.len(), 4);
        for row in rows {
            let number = |value: &serde_json::Value| value.as_f64().ok_or("number");
            let looting = row["looting"].as_i64().ok_or("looting")? as i32;
            let zombies = number(&row["zombies"])?;
            const ROLLS: usize = 200_000;
            let mut ours = [0usize; 6];
            for _ in 0..ROLLS {
                ours[count(0, 2, looting, &mut rng) as usize] += 1;
            }
            let share = zombies / ROLLS as f64;
            let real = row["flesh"].as_array().ok_or("flesh")?;
            let near = |found: f64, expected: f64| {
                (found - expected).abs() <= 3.5 * expected.sqrt() + 1e-9
            };
            for (ours, real) in ours.iter().zip(real) {
                let (ours, real) = (*ours as f64 * share, number(real)?);
                assert!(near(real, ours), "Looting {looting}: {real}, ours {ours}");
            }
            let (rare, ours) = (number(&row["rare"])?, rare_chance(looting) * zombies);
            assert!(
                near(rare, ours),
                "Looting {looting}: {rare} rare, ours {ours}"
            );
        }
        Ok(())
    }
}
