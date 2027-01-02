//! Blows: weapons, armour, damage to mobs and how far it throws them.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::EntityEvent;
use mako_protocol::v774::hud::clientbound::DamageEvent;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_world_v774::ItemRegistry;

use super::sounds::SoundEvent;
use super::{
    DAMAGE_EXPLOSION, DAMAGE_FALL, DAMAGE_GENERIC, DAMAGE_GENERIC_KILL, DAMAGE_LIGHTNING,
    DAMAGE_MOB_ATTACK, DAMAGE_MOB_PROJECTILE, DAMAGE_PLAYER_ATTACK, EVENT_DEATH, Goal, Mob,
    MobKind, MobOutput, Mobs, loot,
};
use crate::v774::items::Rng;

/// Invulnerability after a hit, in ticks; a second hit inside the second half only counts above
/// the first.
const HURT_INVULNERABLE: u32 = 20;
const POSE_INDEX: u8 = 6;
const POSE_DYING: i32 = 7;
/// How far up or down a hit zombie's call for help carries.
const CALL_HEIGHT: f64 = 10.0;
const PANIC_TICKS: u32 = 42;
const PANIC_SPEED: f64 = 1.55;
const PANIC_DISTANCE: f64 = 5.0;

/// Damage left after armour (Wiki: Armor): `armour` points and `toughness`, 25 % per 5 points at
/// most 80 %.
pub fn armour_reduction(damage: f32, armour: f32, toughness: f32) -> f32 {
    let reduced = (armour / 5.0).max(armour - damage / (2.0 + toughness / 4.0));
    damage * (1.0 - reduced.clamp(0.0, 20.0) / 25.0)
}

/// Armour points and toughness of a worn piece (Wiki: Armor).
pub fn armour_piece(name: &str) -> (f32, f32) {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    if name == "turtle_helmet" {
        return (2.0, 0.0);
    }
    let Some((tier, piece)) = name.split_once('_') else {
        return (0.0, 0.0);
    };
    let points = match (tier, piece) {
        ("leather", "helmet") => 1.0,
        ("leather", "chestplate") => 3.0,
        ("leather", "leggings") => 2.0,
        ("leather", "boots") => 1.0,
        ("golden", "helmet") => 2.0,
        ("golden", "chestplate") => 5.0,
        ("golden", "leggings") => 3.0,
        ("golden", "boots") => 1.0,
        ("chainmail", "helmet") => 2.0,
        ("chainmail", "chestplate") => 5.0,
        ("chainmail", "leggings") => 4.0,
        ("chainmail", "boots") => 1.0,
        ("copper", "helmet") => 2.0,
        ("copper", "chestplate") => 4.0,
        ("copper", "leggings") => 3.0,
        ("copper", "boots") => 1.0,
        ("iron", "helmet") => 2.0,
        ("iron", "chestplate") => 6.0,
        ("iron", "leggings") => 5.0,
        ("iron", "boots") => 2.0,
        ("diamond" | "netherite", "helmet") => 3.0,
        ("diamond" | "netherite", "chestplate") => 8.0,
        ("diamond" | "netherite", "leggings") => 6.0,
        ("diamond" | "netherite", "boots") => 3.0,
        _ => return (0.0, 0.0),
    };
    let toughness = match tier {
        "diamond" => 2.0,
        "netherite" => 3.0,
        _ => 0.0,
    };
    (points, toughness)
}

/// Whether armour softens this kind of damage: blows, arrows, explosions and lightning do; falls
/// and fire do not.
pub fn armour_applies(damage_type: i32) -> bool {
    matches!(
        damage_type,
        DAMAGE_PLAYER_ATTACK
            | DAMAGE_MOB_ATTACK
            | DAMAGE_MOB_PROJECTILE
            | DAMAGE_EXPLOSION
            | DAMAGE_LIGHTNING
    )
}

/// The motion packet a melee hit sends the player (recorded: `traces/1.21.11-mobs-ai3`, a zombie
/// beside a standing player sends (0, 0.27516, -0.2184) for strength 0.4): the old motion halved
/// plus the push, then the tick's friction (0.6 * 0.91 on the ground, 0.91 in the air) and
/// gravity, because the real server sends the player's motion after its tick. The player is taken
/// as standing still: sideways 0, falling at one tick of gravity on the ground.
pub fn hit_knockback(direction: [f64; 2], strength: f64, on_ground: bool) -> [f64; 3] {
    let rest_y = if on_ground { -0.0784 } else { 0.0 };
    let push_y = (rest_y / 2.0 + strength).min(0.4);
    let friction = if on_ground { 0.546 } else { 0.91 };
    [
        direction[0] * strength * friction,
        (push_y - 0.08) * 0.98,
        direction[1] * strength * friction,
    ]
}

/// The attacking player, as far as the damage depends on them.
#[derive(Debug, Clone, Copy)]
pub struct Attacker {
    pub entity_id: i32,
    pub position: [f64; 3],
    pub yaw: f32,
    pub sprinting: bool,
    pub falling: bool,
    /// Ticks since the player's last attack.
    pub since_last_attack: u64,
    /// The level of Looting on the weapon.
    pub looting: i32,
}

/// Damage and attack speed of a held item, from the Wiki's Damage page; copper tools count as
/// stone ones.
pub fn weapon(item: Option<&str>) -> (f32, f32) {
    let Some(name) = item.map(|n| n.strip_prefix("minecraft:").unwrap_or(n)) else {
        return (1.0, 4.0);
    };
    let Some((tier, tool)) = name.rsplit_once('_') else {
        return (1.0, 4.0);
    };
    let tier = match tier {
        "wooden" => 0,
        "golden" => 1,
        "stone" | "copper" => 2,
        "iron" => 3,
        "diamond" => 4,
        "netherite" => 5,
        _ => return (1.0, 4.0),
    };
    match tool {
        "sword" => ([4.0, 4.0, 5.0, 6.0, 7.0, 8.0][tier], 1.6),
        "axe" => (
            [7.0, 7.0, 9.0, 9.0, 9.0, 10.0][tier],
            [0.8, 1.0, 0.8, 0.9, 1.0, 1.0][tier],
        ),
        "pickaxe" => ([2.0, 2.0, 3.0, 4.0, 5.0, 6.0][tier], 1.2),
        "shovel" => ([2.5, 2.5, 3.5, 4.5, 5.5, 6.5][tier], 1.0),
        "hoe" => (1.0, [1.0, 4.0, 2.0, 3.0, 4.0, 4.0][tier]),
        _ => (1.0, 4.0),
    }
}

/// The damage of one attack: base damage scaled by the charge of the cooldown, and a critical
/// hit (a falling, non-sprinting attack at a charge above 0.9) ×1.5.
pub fn attack_damage(
    base: f32,
    speed: f32,
    since_last_attack: u64,
    falling: bool,
    sprinting: bool,
) -> f32 {
    let period = 20.0 / speed;
    let charge = ((since_last_attack as f32 + 0.5) / period).clamp(0.0, 1.0);
    let mut damage = base * (0.2 + charge * charge * 0.8);
    if charge > 0.9 && falling && !sprinting {
        damage *= 1.5;
    }
    damage
}

impl Mobs {
    /// Ends a mob as `/kill` does.
    pub fn end(&mut self, id: i32) -> MobOutput {
        let mut out = MobOutput::default();
        if let Some(index) = self.list.iter().position(|mob| mob.id == id) {
            let mut mob = std::mem::replace(
                &mut self.list[index],
                Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
            );
            self.damage_mob(
                &mut mob,
                f32::MAX,
                DAMAGE_GENERIC_KILL,
                None,
                None,
                &mut out,
            );
            self.list[index] = mob;
        }
        out
    }

    /// Applies damage to a mob. Returns (damage applied, died).
    pub(super) fn damage_mob(
        &mut self,
        mob: &mut Mob,
        amount: f32,
        damage_type: i32,
        cause: Option<i32>,
        source_position: Option<[f64; 3]>,
        out: &mut MobOutput,
    ) -> (bool, bool) {
        if mob.is_dead() || amount <= 0.0 {
            return (false, false);
        }
        let mut dealt = amount;
        if mob.hurt_time > HURT_INVULNERABLE / 2 {
            if amount <= mob.last_damage {
                return (false, false);
            }
            dealt = amount - mob.last_damage;
            mob.last_damage = amount;
        } else {
            mob.last_damage = amount;
            mob.hurt_time = HURT_INVULNERABLE;
        }
        if damage_type != DAMAGE_GENERIC_KILL {
            let (worn, toughness, left) = mob.gear.as_ref().map_or((0.0, 0.0, 1.0), |gear| {
                (gear.armour.0, gear.armour.1, gear.protection())
            });
            if armour_applies(damage_type) {
                dealt = armour_reduction(dealt, mob.kind.armour() + worn, toughness);
            }
            dealt *= left;
        }
        mob.health = (mob.health - dealt).max(0.0);
        if !mob.kind.hostile() && damage_type != DAMAGE_FALL {
            // Hurt animals run somewhere near, whatever hurt them.
            // Its own draw, so a hit does not shift what the mob does later.
            let mut rng = Rng::new(mob.id as u64 ^ u64::from(mob.age) << 32);
            let angle = rng.unit() * std::f64::consts::TAU;
            mob.goal = Goal::Wander {
                target: [
                    mob.position[0] + angle.cos() * PANIC_DISTANCE,
                    mob.position[2] + angle.sin() * PANIC_DISTANCE,
                ],
                ticks: PANIC_TICKS,
                speed: PANIC_SPEED,
            };
        }
        mob.idle = 0;
        mob.farm.end_love();
        let died = mob.health <= 0.0;
        out.broadcast.extend(
            (DamageEvent {
                entity_id: mob.id,
                source_type_id: if died && damage_type == DAMAGE_GENERIC {
                    DAMAGE_GENERIC_KILL
                } else {
                    damage_type
                },
                source_cause_id: cause,
                source_direct_id: cause,
                source_position,
            })
            .encode()
            .ok(),
        );
        mob.play(
            if died {
                SoundEvent::Death
            } else {
                SoundEvent::Hurt
            },
            out,
        );
        if died {
            mob.death_time = 1;
            out.broadcast.extend(
                (EntityEvent {
                    entity_id: mob.id,
                    status: EVENT_DEATH,
                })
                .encode()
                .ok(),
            );
            out.broadcast.extend(mob.data_payload(vec![
                EntityDataEntry {
                    index: POSE_INDEX,
                    value: EntityDataValue::Pose(POSE_DYING),
                },
                mob.health_entry(),
            ]));
            self.drop_loot(mob, out);
        } else {
            out.broadcast
                .extend(mob.data_payload(vec![mob.health_entry()]));
        }
        (true, died)
    }

    /// A player hits the mob `id`. `base` and `speed` come from [`weapon`].
    pub fn player_attack(
        &mut self,
        id: i32,
        attacker: Attacker,
        base: f32,
        speed: f32,
        items: &ItemRegistry,
    ) -> (bool, MobOutput) {
        let mut out = MobOutput::default();
        let Some(index) = self.list.iter().position(|mob| mob.id == id) else {
            return (false, out);
        };
        let mut mob = std::mem::replace(
            &mut self.list[index],
            Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
        );
        let centre = mob.centre();
        let reach = ((centre[0] - attacker.position[0]).powi(2)
            + (centre[2] - attacker.position[2]).powi(2))
        .sqrt()
            - mob.kind.size().0 / 2.0;
        if mob.is_dead() || reach > 6.0 || (centre[1] - attacker.position[1]).abs() > 8.0 {
            self.list[index] = mob;
            return (false, out);
        }
        let damage = attack_damage(
            base,
            speed,
            attacker.since_last_attack,
            attacker.falling,
            attacker.sprinting,
        );
        mob.player_hit = Some(mob.age);
        mob.looting = attacker.looting.clamp(0, loot::MOST);
        let (applied, _) = self.damage_mob(
            &mut mob,
            damage,
            DAMAGE_PLAYER_ATTACK,
            Some(attacker.entity_id),
            None,
            &mut out,
        );
        mob.looting = 0;
        if applied {
            mob.provoked = true;
            if mob.kind.hostile() {
                mob.hunt(attacker.entity_id);
            }
            if mob.kind == MobKind::Zombie {
                self.call_zombies(mob.position, attacker.entity_id);
            }
            let dx = attacker.position[0] - mob.position[0];
            let dz = attacker.position[2] - mob.position[2];
            Self::knock(&mut mob, 0.4, dx, dz);
            let charged = attacker.since_last_attack as f32 + 0.5 >= 0.9 * 20.0 / speed;
            if attacker.sprinting && charged {
                let yaw = f64::from(attacker.yaw).to_radians();
                mob.velocity[0] += -yaw.sin() * 0.5;
                mob.velocity[1] += 0.1;
                mob.velocity[2] += yaw.cos() * 0.5;
            }
            out.broadcast.extend(mob.motion_payload());
            if !mob.kind.hostile() && !mob.is_dead() {
                // Passive mobs run from what hit them.
                let away = [
                    mob.position[0] - dx.signum() * 12.0,
                    mob.position[2] - dz.signum() * 12.0,
                ];
                // The real cow ran at 2.4 times its walking pace (input and scale both grow with the speed: 1.55 squared) for about 45 ticks after the last hit.
                mob.goal = Goal::Wander {
                    target: away,
                    ticks: PANIC_TICKS,
                    speed: mob.panic_speed.max(PANIC_SPEED),
                };
            }
        }
        self.list[index] = mob;
        self.flush_loot(items, &mut out);
        (applied, out)
    }

    /// Zombies with nothing to do join against whoever hit one of them.
    fn call_zombies(&mut self, from: [f64; 3], player: i32) {
        let range = MobKind::Zombie.follow_range();
        for other in &mut self.list {
            // Id 0 stands in for the mob that was hit.
            if other.id != 0
                && other.kind == MobKind::Zombie
                && other.target.is_none()
                && !other.is_dead()
                && (other.position[0] - from[0]).hypot(other.position[2] - from[2]) <= range
                && (other.position[1] - from[1]).abs() <= CALL_HEIGHT
            {
                other.hunt(player);
            }
        }
    }

    /// Standard knockback: halves the old motion and pushes away from `(dx, dz)`.
    fn knock(mob: &mut Mob, strength: f64, dx: f64, dz: f64) {
        let mut length = (dx * dx + dz * dz).sqrt();
        let (mut dx, mut dz) = (dx, dz);
        if length < 1.0e-4 {
            let angle = mob.rng.unit() * std::f64::consts::TAU;
            dx = angle.cos();
            dz = angle.sin();
            length = 1.0;
        }
        mob.velocity[0] = mob.velocity[0] / 2.0 - dx / length * strength;
        mob.velocity[2] = mob.velocity[2] / 2.0 - dz / length * strength;
        if mob.on_ground {
            mob.velocity[1] = (mob.velocity[1] / 2.0 + strength).min(0.4);
            mob.on_ground = false;
        }
    }
}
