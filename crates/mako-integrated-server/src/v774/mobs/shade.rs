//! What the sun does to zombies and skeletons, and how skeletons get out of it. Recorded from the real
//! server with 60 skeletons at noon, at night and in a storm (`1.21.11-mobs-sun`, run 52341356066).

use super::collision::solid_at;
use super::{Gear, Intent, Mob, MobKind, MobOutput, Mobs, World, spawn_lists};
use crate::v774::commands::Sky;

/// 36 of them caught fire after 27 ticks in the sun on average, and 12 had last caught fire 18 ticks before
/// they were in the shade: together once in 25 ticks. Zombies burned as soon (`1.21.11-mob-gear-2/d_sun`,
/// run 52342336122: 10 after 23.5 ticks on average, and 30 helmets worn 740 times in 38,790 ticks, which
/// happens every second time).
const IGNITES: f64 = 1.0 / 25.0;
/// How long one flame lasts. In the shade they burned on for 114 to 154 ticks.
const FLAME: u32 = 160;
/// Under a darker sky nobody catches fire (Minecraft Wiki, Skeleton: above 11). In the recorded storm the
/// last one did after 48 ticks, while the sky was still getting dark.
const BURNING_SKY: i32 = 12;
/// A burning skeleton found the shade from 10 blocks away and never from 11, and set off 7 ticks after it
/// caught fire: ten random places every other tick, in a box this wide and this high around its feet, do the
/// same.
const LOOKS: usize = 10;
const SQUARE: f64 = 20.0;
const BELOW: i32 = 3;
const HEIGHTS: i32 = 6;
const LOOKS_EVERY: u32 = 2;
/// How far ahead it sees that the shade ends: it stopped 0.3 blocks before the edge of the roof's last
/// block.
const AHEAD: f64 = 0.8;
const ARRIVED: f64 = 0.5;
/// Longer than any way to the shade takes.
const GIVES_UP: u32 = 200;

/// The shade a skeleton runs to, and for how long it still tries.
#[derive(Debug, Clone, Copy)]
pub(super) struct Refuge {
    column: [f64; 2],
    ticks: u32,
}

/// Whether the open sky burns at this hour and in this weather.
pub(super) fn sun_burns(time_of_day: i64, sky: Sky) -> bool {
    sky != Sky::Thunder && 15 - spawn_lists::darkening(time_of_day, sky) >= BURNING_SKY
}

impl Mobs {
    fn in_shade(ctx: &mut World, [x, y, z]: [f64; 3]) -> bool {
        !Self::sky_exposed(ctx, x.floor() as i32, y.floor() as i32, z.floor() as i32)
    }

    /// One tick in the sun, in the rain or in water.
    pub(super) fn burn(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        sunny: bool,
        in_water: bool,
        out: &mut MobOutput,
    ) {
        let [x, y, z] = mob.position;
        let (column, head) = ([x.floor() as i32, z.floor() as i32], y + mob.size().1);
        let open = (sunny || self.sky != Sky::Clear)
            && Self::sky_exposed(ctx, column[0], head.floor() as i32, column[1]);
        let wet =
            in_water || open && self.sky != Sky::Clear && ctx.world.rains_at(column[0], column[1]);
        if wet {
            mob.burning = 0;
        } else if open && sunny && mob.kind.burns() && mob.rng.unit() < IGNITES {
            // A helmet keeps the fire off and wears down instead, half as often.
            if mob.gear.as_ref().is_some_and(Gear::has_helmet) {
                if mob.rng.unit() < 0.5
                    && let Some(gear) = &mut mob.gear
                {
                    let id = mob.id;
                    out.broadcast.extend(gear.wear_helmet(id, ctx.items));
                }
            } else {
                mob.burning = mob.burning.max(FLAME);
            }
        }
    }

    /// The way of a burning skeleton to the shade. In the recording nobody gave up a hunt for it, and nobody
    /// on the way there began one.
    pub(super) fn flee_sun(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        sunny: bool,
    ) -> Option<Intent> {
        if mob.kind != MobKind::Skeleton {
            return None;
        }
        if mob.refuge.is_none()
            && mob.target.is_none()
            && sunny
            && mob.burning > 0
            && mob.age.is_multiple_of(LOOKS_EVERY)
            && !Self::in_shade(ctx, mob.position)
        {
            mob.refuge = self.find_shade(mob, ctx);
        }
        let refuge = mob.refuge.as_mut()?;
        let [x, z] = refuge.column;
        refuge.ticks = refuge.ticks.saturating_sub(1);
        if refuge.ticks == 0 || (x - mob.position[0]).hypot(z - mob.position[2]) < ARRIVED {
            mob.refuge = None;
            return None;
        }
        Some(Intent {
            walk_to: Some((refuge.column, 1.0)),
            ..Intent::default()
        })
    }

    fn find_shade(&mut self, mob: &mut Mob, ctx: &mut World) -> Option<Refuge> {
        let [x, y, z] = mob.position.map(f64::floor);
        for _ in 0..LOOKS {
            let mut middle =
                |from: f64| from + (mob.rng.unit() * SQUARE).floor() - SQUARE / 2.0 + 0.5;
            let column = [middle(x), middle(z)];
            let feet = y as i32 - BELOW + (mob.rng.unit() * f64::from(HEIGHTS)) as i32;
            let cell = column.map(|v| v.floor() as i32);
            if !solid_at(ctx.world, ctx.blocks, cell[0], feet, cell[1])
                && Self::in_shade(ctx, [column[0], f64::from(feet), column[1]])
                && self
                    .surface(ctx, column[0], column[1], feet, HEIGHTS)
                    .is_some()
            {
                return Some(Refuge {
                    column,
                    ticks: GIVES_UP,
                });
            }
        }
        None
    }

    /// By day a skeleton in the shade does not walk out of it.
    pub(super) fn stay_in_shade(mob: &mut Mob, ctx: &mut World, sunny: bool, intent: &mut Intent) {
        let Some((target, _)) = intent.walk_to else {
            return;
        };
        if !sunny || mob.kind != MobKind::Skeleton || mob.refuge.is_some() {
            return;
        }
        let [x, y, z] = mob.position;
        let (dx, dz) = (target[0] - x, target[1] - z);
        let far = dx.hypot(dz).max(1.0e-3);
        let next = [x + dx / far * AHEAD, y, z + dz / far * AHEAD];
        if Self::in_shade(ctx, mob.position) && !Self::in_shade(ctx, next) {
            intent.walk_to = None;
            mob.path.clear();
            mob.end_walk();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Fixture, player, quiet};
    use super::super::{Goal, MobOutput};
    use super::*;

    const NOON: i64 = 6000;
    /// Places of the recorded scenes: three with the roof within 10 blocks, two without.
    const NEAR: [[f64; 2]; 3] = [[0.5, 0.5], [3.5, 6.5], [14.5, 5.5]];
    const FAR: [[f64; 2]; 2] = [[-4.5, -3.5], [8.5, -12.5]];

    /// A roof of 5 x 5 blocks, three blocks over the ground, at the place of the recorded one.
    fn roofed() -> Fixture {
        let mut fx = Fixture::new();
        let y = fx.surface() as i32 + 3;
        for x in 6..=10 {
            for z in -2..=2 {
                assert!(fx.world.set_block(x, y, z, 1));
            }
        }
        fx
    }

    fn under_roof(position: [f64; 3]) -> bool {
        (6.0..11.0).contains(&position[0]) && (-2.0..3.0).contains(&position[2])
    }

    #[derive(Debug)]
    struct Seen {
        lit: Option<u32>,
        shade: Option<u32>,
        left: bool,
    }

    fn watch(kind: MobKind, starts: &[[f64; 2]], sky: Sky, time: i64) -> Vec<Seen> {
        let mut fx = roofed();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.set_sky(sky);
        let mut seen = Vec::new();
        for _ in 0..40 {
            let ids: Vec<i32> = starts
                .iter()
                .map(|[x, z]| mobs.spawn(kind, [*x, ground, *z], 0.0).0)
                .collect();
            let mut now: Vec<Seen> = ids
                .iter()
                .map(|_| Seen {
                    lit: None,
                    shade: None,
                    left: false,
                })
                .collect();
            for tick in 1..=300 {
                fx.tick(
                    &mut mobs,
                    &[player([0.5, ground, -60.5])],
                    time,
                    &mut MobOutput::default(),
                );
                for (id, seen) in ids.iter().zip(&mut now) {
                    let Some(mob) = mobs.get(*id) else {
                        continue;
                    };
                    if mob.burning > 0 {
                        seen.lit.get_or_insert(tick);
                    }
                    if under_roof(mob.position) {
                        seen.shade.get_or_insert(tick);
                    } else if seen.shade.is_some() {
                        seen.left = true;
                    }
                }
            }
            mobs.list.clear();
            seen.extend(now);
        }
        seen
    }

    #[test]
    fn skeletons_run_to_the_shade_as_the_recorded_ones() {
        let seen = watch(MobKind::Skeleton, &NEAR, Sky::Clear, NOON);
        let lit: Vec<u32> = seen.iter().filter_map(|s| s.lit).collect();
        let mean = f64::from(lit.iter().sum::<u32>()) / lit.len() as f64;
        assert!((19.0..33.0).contains(&mean), "on fire after {mean}");
        let shade = seen.iter().filter_map(|s| s.shade);
        // Recorded: 48 to 86 ticks after the start for all nine, 66 on average.
        assert!(shade.clone().count() * 10 >= seen.len() * 9);
        let mean = f64::from(shade.clone().sum::<u32>()) / shade.count() as f64;
        assert!((50.0..95.0).contains(&mean), "in the shade after {mean}");
        assert!(seen.iter().all(|s| !s.left), "none of them comes out again");
    }

    /// Recorded: with the head turned as far as it goes, a strolling mob still walks where its body points
    /// (`1.21.11-mobs-sun` and `1.21.11-mobs-ai`: head and body up to 75 degrees apart).
    #[test]
    fn a_mob_that_looks_aside_still_walks_to_its_goal() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        for angle in [100.0f64, 140.0, 180.0, 220.0, 260.0] {
            let mut mobs = quiet();
            let (id, _) = mobs.spawn(MobKind::Skeleton, [0.5, ground, 0.5], 0.0);
            let mob = mobs.list.iter_mut().find(|mob| mob.id == id).unwrap();
            mob.goal = Goal::Wander {
                target: [0.5, 8.5],
                ticks: 200,
                speed: 1.0,
            };
            mob.look_ticks = 200;
            let (sin, cos) = angle.to_radians().sin_cos();
            mob.look_target = Some([0.5 - sin * 500.0, ground + 1.74, 0.5 + cos * 500.0]);
            for _ in 1..=30 {
                fx.tick(
                    &mut mobs,
                    &[player([0.5, ground, -60.5])],
                    18_000,
                    &mut MobOutput::default(),
                );
            }
            let mob = mobs.get(id).unwrap();
            assert!(
                (mob.position[0] - 0.5).abs() < 0.1,
                "{angle}: {:?}",
                mob.position
            );
            assert!(mob.position[2] > 3.0, "{angle}: {:?}", mob.position);
        }
    }

    #[test]
    fn who_is_too_far_from_the_shade_or_no_skeleton_burns_where_it_is() {
        let far = watch(MobKind::Skeleton, &FAR, Sky::Clear, NOON);
        let near = watch(MobKind::Zombie, &NEAR, Sky::Clear, NOON);
        // Later one or the other has strolled there.
        for (name, seen) in [("far", far), ("zombie", near)] {
            let found = seen
                .iter()
                .filter(|s| s.shade.is_some_and(|t| t < 90))
                .count();
            assert!(found * 8 < seen.len(), "{name}: {found} of {}", seen.len());
            assert!(seen.iter().filter(|s| s.lit.is_some()).count() * 10 > seen.len() * 9);
        }
    }

    #[test]
    fn nobody_burns_at_night_or_in_a_storm() {
        for (sky, time) in [(Sky::Clear, 18_000), (Sky::Thunder, NOON)] {
            assert!(
                watch(MobKind::Skeleton, &NEAR[..1], sky, time)
                    .iter()
                    .all(|s| s.lit.is_none())
            );
        }
    }

    #[test]
    fn the_sun_burns_in_clear_weather_and_never_in_a_storm() {
        for (time, clear, rain) in [
            (0, true, true),
            (6000, true, true),
            (12_009, true, true),
            (12_010, true, false),
            (12_541, true, false),
            (12_542, false, false),
            (23_459, false, false),
            (23_460, true, false),
            (23_992, true, true),
        ] {
            assert_eq!(sun_burns(time, Sky::Clear), clear, "{time}");
            assert_eq!(sun_burns(time, Sky::Rain), rain, "{time}");
            assert!(!sun_burns(time, Sky::Thunder));
        }
    }
}
