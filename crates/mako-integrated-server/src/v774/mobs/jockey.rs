//! Baby zombies that ride chickens.
//!
//! How often, the experience and the disc are from the Wiki (Chicken Jockey) and fit the real
//! server: of 2,171 baby zombies 115 brought a chicken along, and all 23 that a player killed left
//! the disc. Seat, speed and the order of the packets are from `1.21.11-mob-gear-2` (Oracle run
//! 52342336122), the fall and the reach from `1.21.11-mob-gear-3` (52352841633).

use std::collections::VecDeque;

use mako_protocol::Packet;
use mako_protocol::v774::entities::clientbound::SetPassengers;
use rustc_hash::FxHashMap;

use super::{Husbandry, Intent, Mob, MobKind, MobOutput, Mobs};

const CHANCE: f64 = 0.05;
/// Half the box in which it looks for a chicken that is already there.
const SEARCH: [f64; 3] = [5.0, 3.0, 5.0];
/// Where the zombie sits: this far above the chicken's feet and behind its middle.
const SEAT_HEIGHT: f64 = 0.35;
const SEAT_BACK: f64 = 0.1;
/// A ridden chicken gains 0.0625 blocks a tick, which makes 0.1377 on plain ground.
const RIDDEN_SPEED: f64 = 1.0102;
pub const EXPERIENCE: i32 = 10;
pub const DISC: &str = "minecraft:music_disc_lava_chicken";
/// So far off that the next packet of its place is not a step from the old one.
const NOWHERE: f64 = 1.0e9;

/// The part of a mob that rides or is ridden.
#[derive(Debug, Clone, Copy, Default)]
pub struct Jockey {
    /// The chicken under a zombie.
    pub steed: Option<i32>,
    /// The zombie on a chicken.
    pub rider: Option<i32>,
    /// Where the rider wants to go.
    towards: Option<[f64; 2]>,
    /// A chicken that is or was ridden: it lays no eggs and leaves like a monster.
    pub ridden: bool,
}

impl Mobs {
    /// The baby zombie that appeared last climbs on a chicken near by or brings one along.
    pub(super) fn maybe_ride(&mut self, out: &mut MobOutput) {
        let Some(zombie) = self.list.last() else {
            return;
        };
        let (rider, at, yaw) = (zombie.id, zombie.position, zombie.yaw);
        if self.rng().unit() < CHANCE {
            let steed = self.list.iter().find(|mob| {
                let near = (0..3).all(|i| (mob.position[i] - at[i]).abs() <= SEARCH[i]);
                mob.kind == MobKind::Chicken && !mob.is_dead() && mob.jockey.rider.is_none() && near
            });
            if let Some(steed) = steed.map(|mob| mob.id) {
                self.mount(rider, steed, out);
                return;
            }
        }
        if self.rng().unit() < CHANCE && self.has_room(true) {
            let chicken = self.spawn_with(MobKind::Chicken, at, yaw, Husbandry::default(), false);
            out.broadcast.extend(chicken);
            if let Some(steed) = self.list.last().map(|mob| mob.id) {
                self.mount(rider, steed, out);
            }
        }
    }

    pub(super) fn mount(&mut self, rider: i32, steed: i32, out: &mut MobOutput) {
        // The chicken steps first, its rider hits from where that brought it.
        let place = |id| self.list.iter().position(|mob| mob.id == id);
        if let (Some(above), Some(below)) = (place(rider), place(steed))
            && above < below
        {
            self.list.swap(above, below);
        }
        for mob in &mut self.list {
            if mob.id == rider {
                mob.jockey.steed = Some(steed);
            } else if mob.id == steed {
                mob.jockey.rider = Some(rider);
                mob.jockey.ridden = true;
                out.broadcast.extend(mob.passengers_payload());
            }
        }
    }

    /// Lets the rider lead: its way becomes the chicken's. True for the rider, which takes no step
    /// of its own.
    pub(super) fn lead(&mut self, mob: &Mob, intent: &mut Intent) -> bool {
        if mob.jockey.rider.is_some() {
            *intent = Intent {
                walk_to: mob.jockey.towards.map(|to| (to, RIDDEN_SPEED)),
                ..Intent::default()
            };
            return false;
        }
        let Some(steed) = mob.jockey.steed else {
            return false;
        };
        // In the air it does not set out (`1.21.11-mob-gear-3/d_jockey`, dropped from 12 blocks).
        if let Some(chicken) = self.list.iter_mut().find(|other| other.id == steed)
            && chicken.on_ground
        {
            chicken.jockey.towards = intent.walk_to.map(|(to, _)| to);
        }
        true
    }

    pub(super) fn take_seat(&self, mob: &mut Mob) {
        let steed = mob.jockey.steed;
        if let Some(steed) = steed.and_then(|id| self.list.iter().find(|other| other.id == id)) {
            mob.position = steed.seat();
        }
    }

    /// After all have moved: riders go along, and whoever lost the other is on its own again.
    pub(super) fn seat_riders(&mut self, out: &mut MobOutput) {
        for at in 0..self.list.len() {
            let Jockey { steed, rider, .. } = self.list[at].jockey;
            if let Some(steed) = steed {
                let chicken = self.list.iter().find(|mob| mob.id == steed);
                let seat = chicken.map(|mob| (mob.seat(), mob.yaw));
                let mob = &mut self.list[at];
                if let Some((seat, yaw)) = seat {
                    mob.position = seat;
                    mob.sent_position = seat;
                    mob.velocity = [0.0; 3];
                    mob.sent_velocity = [0.0; 3];
                    mob.fall_distance = 0.0;
                    mob.on_ground = false;
                    mob.blocked = false;
                    mob.yaw = yaw;
                } else {
                    mob.jockey.steed = None;
                    mob.sent_position[1] = NOWHERE;
                }
            } else if let Some(rider) = rider {
                let zombie = self.list.iter().find(|mob| mob.id == rider);
                let (there, leads) = (zombie.is_some(), zombie.is_some_and(|mob| !mob.is_dead()));
                let mob = &mut self.list[at];
                if !leads {
                    mob.jockey.towards = None;
                }
                if !there {
                    mob.jockey.rider = None;
                    out.broadcast.extend(mob.passengers_payload());
                }
            }
        }
    }

    /// Saved riders find their chickens again.
    pub(super) fn remount(&mut self) {
        const REACH: f64 = 0.2;
        let cell = |at: [f64; 3]| at.map(|v| v.floor() as i32);
        let riders: Vec<usize> = (0..self.list.len())
            .filter(|&at| self.list[at].jockey.steed == Some(0))
            .collect();
        if riders.is_empty() {
            return;
        }
        // The seats on all chickens by block. Looking through the list for each rider takes minutes
        // in a large world.
        let mut seats: FxHashMap<[i32; 3], VecDeque<(usize, [f64; 3])>> = FxHashMap::default();
        for (at, mob) in self.list.iter().enumerate() {
            if mob.kind == MobKind::Chicken && mob.jockey.rider.is_none() {
                let seat = mob.seat();
                seats.entry(cell(seat)).or_default().push_back((at, seat));
            }
        }
        for rider in riders {
            let place = self.list[rider].position;
            let [low, high] = [-REACH, REACH].map(|off| cell(place.map(|v| v + off)));
            let mut nearest: Option<(usize, [i32; 3], usize)> = None;
            for x in low[0]..=high[0] {
                for y in low[1]..=high[1] {
                    for z in low[2]..=high[2] {
                        let Some(here) = seats.get(&[x, y, z]) else {
                            continue;
                        };
                        let under = here.iter().position(|(_, seat)| {
                            (0..3).all(|axis| (seat[axis] - place[axis]).abs() < REACH)
                        });
                        let found = under.map(|nth| (here[nth].0, [x, y, z], nth));
                        nearest = nearest.into_iter().chain(found).min();
                    }
                }
            }
            let Some((steed, block, nth)) = nearest else {
                self.list[rider].jockey.steed = None;
                continue;
            };
            if let Some(here) = seats.get_mut(&block) {
                here.remove(nth);
            }
            let ids = [rider, steed].map(|at| self.list[at].id);
            self.list[rider].jockey.steed = Some(ids[1]);
            let chicken = &mut self.list[steed].jockey;
            (chicken.rider, chicken.ridden) = (Some(ids[0]), true);
            // As in `mount`. Neither is looked at again, so the other places stay right.
            if rider < steed {
                self.list.swap(rider, steed);
            }
        }
    }
}

impl Mob {
    fn seat(&self) -> [f64; 3] {
        let (sin, cos) = f64::from(self.yaw).to_radians().sin_cos();
        [
            self.position[0] + sin * SEAT_BACK,
            self.position[1] + SEAT_HEIGHT,
            self.position[2] - cos * SEAT_BACK,
        ]
    }

    pub(super) fn passengers_payload(&self) -> Option<Vec<u8>> {
        (SetPassengers {
            entity_id: self.id,
            passengers: self.jockey.rider.into_iter().collect(),
        })
        .encode()
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Fixture, player, quiet};
    use super::super::{ItemRegistry, SavedMobsV774};
    use super::*;

    fn jockey(mobs: &mut Mobs, at: [f64; 3]) -> (i32, i32) {
        let (steed, _) = mobs.spawn(MobKind::Chicken, at, 0.0);
        let baby = Husbandry::wild(0, true);
        mobs.spawn_with(MobKind::Zombie, at, 0.0, baby, false);
        let rider = mobs.list.last().map_or(0, |mob| mob.id);
        mobs.mount(rider, steed, &mut MobOutput::default());
        (rider, steed)
    }

    /// `1.21.11-mob-gear-2/a_chase`, ticks 60 to 122: the chicken goes 0.1377 blocks a tick and the
    /// zombie sits 0.35 above it and 0.1 behind.
    #[test]
    fn a_jockey_rides_at_the_player_like_the_real_one() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (rider, steed) = jockey(&mut mobs, [0.5, ground, 14.5]);
        let players = [player([0.5, ground, 0.5])];
        let mut before = 14.5;
        for tick in 0..200 {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            let at = |id| mobs.get(id).map(|mob| mob.position).unwrap_or_default();
            let (zombie, chicken) = (at(rider), at(steed));
            if (80..90).contains(&tick) {
                let step = before - chicken[2];
                assert!((step - 0.1377).abs() < 1e-3, "tick {tick}: {step}");
                assert!((zombie[1] - chicken[1] - 0.35).abs() < 1e-9);
                assert!((zombie[2] - chicken[2] - 0.1).abs() < 1e-3);
            }
            before = chicken[2];
            if !out.hits.is_empty() {
                // The packets of the three real first blows leave the chicken 1.22, 1.23 and 1.30
                // blocks from the player, one step after 1.36 to 1.43.
                let distance = chicken[2] - 0.5;
                assert!((1.19..1.33).contains(&distance), "tick {tick}: {distance}");
                return;
            }
        }
        panic!("never hit");
    }

    /// `1.21.11-mob-gear-3/d_jockey`, ticks 311 to 419 (Oracle run 52352841633): 12 blocks down in 108
    /// ticks, at last 0.1142 a tick, straight down and without harm.
    #[test]
    fn a_jockey_flutters_straight_down() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (rider, steed) = jockey(&mut mobs, [0.5, ground + 12.0, 12.5]);
        let players = [player([0.5, ground, 0.5])];
        let mut height = 12.0;
        for tick in 1..200 {
            fx.tick(&mut mobs, &players, 18_000, &mut MobOutput::default());
            let [x, y, z] = mobs.get(steed).unwrap().position;
            let above = y - ground;
            if above > 0.0 {
                assert_eq!((x, z), (0.5, 12.5), "tick {tick}");
            }
            if (60..90).contains(&tick) {
                assert!((height - above - 0.1142).abs() < 1e-3, "{}", height - above);
            }
            if above <= 0.0 {
                assert!((106..=111).contains(&tick), "{tick}");
                assert_eq!(mobs.get(rider).unwrap().health, 20.0);
                return;
            }
            height = above;
        }
        panic!("never lands");
    }

    #[test]
    fn whoever_is_left_goes_on_alone() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let players = [player([0.5, ground, 30.5])];
        for dies in [MobKind::Chicken, MobKind::Zombie] {
            let mut mobs = quiet();
            let (rider, steed) = jockey(&mut mobs, [0.5, ground, 0.5]);
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            let (gone, left) = match dies {
                MobKind::Chicken => (steed, rider),
                _ => (rider, steed),
            };
            for mob in mobs.list.iter_mut().filter(|mob| mob.id == gone) {
                mob.health = 0.0;
                mob.death_time = 1;
            }
            for _ in 0..40 {
                fx.tick(&mut mobs, &players, 18_000, &mut out);
            }
            assert!(mobs.get(gone).is_none());
            let mob = mobs.get(left).unwrap();
            assert!(mob.jockey.steed.is_none() && mob.jockey.rider.is_none());
            assert!(
                (mob.position[1] - ground).abs() < 1e-6,
                "back on the ground"
            );
            assert_eq!(mob.jockey.ridden, dies == MobKind::Zombie);
        }
    }

    /// The real server's 2,171 baby zombies brought 115 chickens along where none stood near
    /// (`mg_normal`, `mg_flesh` and `mg_chickens`).
    #[test]
    fn as_many_ride_as_on_the_real_server() {
        const BABIES: usize = 20_000;
        let mut mobs = quiet();
        let mut ridden = 0;
        for _ in 0..BABIES {
            let baby = Husbandry::wild(0, true);
            mobs.spawn_with(MobKind::Zombie, [0.5, 64.0, 0.5], 0.0, baby, false);
            mobs.maybe_ride(&mut MobOutput::default());
            ridden += usize::from(mobs.list.len() == 2);
            mobs.list.clear();
        }
        let ours = ridden as f64 / BABIES as f64 * 2171.0;
        assert!((115.0 - ours).abs() < 3.0 * ours.sqrt(), "{ours}");
        mobs.spawn(MobKind::Chicken, [4.5, 64.0, 4.5], 0.0);
        let steed = mobs.list[0].id;
        let mut on_it = 0;
        for _ in 0..BABIES {
            let baby = Husbandry::wild(0, true);
            mobs.spawn_with(MobKind::Zombie, [0.5, 64.0, 0.5], 0.0, baby, false);
            mobs.maybe_ride(&mut MobOutput::default());
            on_it += usize::from(mobs.list[0].jockey.rider.is_some());
            mobs.list[0].jockey = Jockey::default();
            mobs.list.retain(|mob| mob.id == steed);
        }
        let share = on_it as f64 / BABIES as f64;
        assert!((share - CHANCE).abs() < 0.006, "{share}");
    }

    /// 65,536 riders without a chicken took 159 s to put back when each looked through all mobs.
    #[test]
    fn many_saved_riders_find_their_chickens_at_once() {
        let begun = std::time::Instant::now();
        let mut mobs = quiet();
        for n in 0..20_000 {
            let at = [f64::from(n % 200) * 1.5, 64.0, f64::from(n / 200) * 1.5];
            // Every second one has a chicken, and some of these come after it.
            if n % 4 == 0 {
                mobs.spawn(MobKind::Chicken, at, 0.0);
            }
            mobs.spawn(MobKind::Zombie, [at[0], at[1] + 0.35, at[2] - 0.1], 0.0);
            if let Some(zombie) = mobs.list.last_mut() {
                zombie.jockey.steed = Some(0);
            }
            if n % 4 == 2 {
                mobs.spawn(MobKind::Chicken, at, 0.0);
            }
        }
        mobs.remount();
        assert!(begun.elapsed().as_secs() < 10, "{:?}", begun.elapsed());
        let places: FxHashMap<i32, usize> = (0..)
            .zip(&mobs.list)
            .map(|(at, mob)| (mob.id, at))
            .collect();
        let mut riding = 0;
        for (at, zombie) in mobs.list.iter().enumerate() {
            let Some(steed) = zombie.jockey.steed else {
                continue;
            };
            riding += 1;
            let chicken = &mobs.list[places[&steed]];
            assert_eq!(chicken.jockey.rider, Some(zombie.id));
            assert!(places[&steed] < at, "the chicken steps first");
            assert!((chicken.position[0] - zombie.position[0]).abs() < 1.0e-9);
            assert!((chicken.position[2] - zombie.position[2]).abs() < 0.2);
        }
        assert_eq!(riding, 10_000);
        assert!(mobs.list.iter().all(|mob| mob.jockey.steed != Some(0)));
    }

    #[test]
    fn a_saved_jockey_sits_on_its_chicken_again() -> Result<(), Box<dyn std::error::Error>> {
        let items = ItemRegistry::from_items_report(br#"{"minecraft:air": {}}"#)?;
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        jockey(&mut mobs, [0.5, ground, 0.5]);
        mobs.spawn(MobKind::Zombie, [8.5, ground, 0.5], 0.0);
        fx.tick(
            &mut mobs,
            &[player([0.5, ground, 30.5])],
            18_000,
            &mut MobOutput::default(),
        );
        let saved: SavedMobsV774 = mobs.to_saved(&items);
        let mut back = quiet();
        back.restore(&saved, &items);
        assert_eq!(back.list[0].kind, MobKind::Chicken);
        let chicken = &back.list[0].jockey;
        assert_eq!(chicken.rider, Some(back.list[1].id));
        assert_eq!(back.list[1].jockey.steed, Some(back.list[0].id));
        assert!(back.list[2].jockey.steed.is_none());
        Ok(())
    }
}
