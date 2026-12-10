//! Beds: using one sets the respawn point and, at night, puts the player to
//! sleep until morning.

use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};

use super::*;

const DAY_TICKS: i64 = 24_000;
const NIGHT_START: i64 = 12_542;
const NIGHT_END: i64 = 23_459;
const SLEEP_TICKS: u32 = 100;
const BED_TOP: f64 = 0.5625;
const SLEEP_REACH_XZ: f64 = 3.0;
const SLEEP_REACH_Y: f64 = 2.0;
const ENTITY_POSE: u8 = 6;
const ENTITY_BED: u8 = 14;
const POSE_STANDING: i32 = 0;
const POSE_SLEEPING: i32 = 2;
const NOT_NIGHT: &str = "You can only sleep at night";
const TOO_FAR: &str = "You may not rest now; the bed is too far away";
const RESPAWN_SET: &str = "Respawn point set";
const BED_MISSING: &str = "Your home bed was missing or obstructed";

/// A player lying in a bed.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sleeping {
    bed: BlockPos,
    ticks: u32,
    /// Where the player stands up: a free spot beside the bed.
    wake: [f64; 3],
}

impl Session {
    fn is_night(&self) -> bool {
        (NIGHT_START..=NIGHT_END).contains(&self.time_of_day.rem_euclid(DAY_TICKS))
    }

    fn say(&mut self, text: &str, action_bar: bool, out: &mut Output) -> Result<(), SessionError> {
        out.send(&play_cb::SystemChat {
            content: Nbt::String(text.into()),
            action_bar,
        })
    }

    fn send_sleep_state(
        &mut self,
        sleeping: Option<BlockPos>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        out.send_all(&SetEntityData {
            entity_id: self.entity_id,
            entries: vec![
                EntityDataEntry {
                    index: ENTITY_POSE,
                    value: EntityDataValue::Pose(if sleeping.is_some() {
                        POSE_SLEEPING
                    } else {
                        POSE_STANDING
                    }),
                },
                EntityDataEntry {
                    index: ENTITY_BED,
                    value: EntityDataValue::OptionalBlockPos(sleeping),
                },
            ],
        })
    }

    /// Right-click on a bed: sets the respawn point, then lies down when it
    /// is night and the bed is close enough.
    pub(super) fn use_bed(
        &mut self,
        pos: BlockPos,
        state: u32,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let Some(head) = self.bed_head(pos, state) else {
            return Ok(());
        };
        if self.sleeping.is_some() {
            return Ok(());
        }
        if self.bed_spawn != Some(head) {
            self.bed_spawn = Some(head);
            self.say(RESPAWN_SET, false, out)?;
        }
        if !self.is_night() {
            return self.say(NOT_NIGHT, true, out);
        }
        let dx = f64::from(head.x) + 0.5 - self.position[0];
        let dz = f64::from(head.z) + 0.5 - self.position[2];
        let dy = f64::from(head.y) - self.position[1];
        if dx.abs() > SLEEP_REACH_XZ || dz.abs() > SLEEP_REACH_XZ || dy.abs() > SLEEP_REACH_Y {
            return self.say(TOO_FAR, true, out);
        }
        self.cancel_eating(out)?;
        let wake = self.stand_beside(head, world);
        self.sleeping = Some(Sleeping {
            bed: head,
            ticks: 0,
            wake,
        });
        self.position = [
            f64::from(head.x) + 0.5,
            f64::from(head.y) + BED_TOP,
            f64::from(head.z) + 0.5,
        ];
        self.on_ground = true;
        self.last_move = None;
        self.send_position(out)?;
        self.send_sleep_state(Some(head), out)
    }

    /// Gets up. `morning` is true after a whole night's sleep, which moves
    /// the clock to the next sunrise.
    pub(super) fn wake_up(&mut self, morning: bool, out: &mut Output) -> Result<(), SessionError> {
        let Some(sleeping) = self.sleeping.take() else {
            return Ok(());
        };
        self.position = sleeping.wake;
        self.on_ground = true;
        self.last_move = None;
        if morning {
            out.time_of_day = Some((self.time_of_day.div_euclid(DAY_TICKS) + 1) * DAY_TICKS);
        }
        self.send_position(out)?;
        self.send_sleep_state(None, out)
    }

    pub(super) fn tick_sleeping(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let Some(sleeping) = &mut self.sleeping else {
            return Ok(());
        };
        sleeping.ticks += 1;
        if sleeping.ticks >= SLEEP_TICKS {
            return self.wake_up(true, out);
        }
        if !self.is_night() {
            return self.wake_up(false, out);
        }
        Ok(())
    }

    /// Wakes the player when the bed they lie in has been broken.
    pub(super) fn check_bed(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let Some(sleeping) = self.sleeping else {
            return Ok(());
        };
        if !self.is_bed_at(sleeping.bed, world) {
            self.wake_up(false, out)?;
        }
        Ok(())
    }

    fn is_bed_at(&self, pos: BlockPos, world: &mut ServerWorld) -> bool {
        world
            .block(pos.x, pos.y, pos.z)
            .and_then(|state| self.config.blocks.short_name(state))
            .is_some_and(|name| name.ends_with(BED_SUFFIX))
    }

    /// A free spot to stand beside the bed head, on top of the bed when
    /// every side is blocked.
    fn stand_beside(&self, bed: BlockPos, world: &mut ServerWorld) -> [f64; 3] {
        let blocks = &self.config.blocks;
        let mut free = |x: i32, y: i32, z: i32| {
            let mut air = |y: i32| {
                world
                    .block(x, y, z)
                    .is_some_and(|state| blocks.is_air(state))
            };
            air(y) && air(y + 1)
        };
        let around = [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
        ];
        for (dx, dz) in around {
            let (x, z) = (bed.x + dx, bed.z + dz);
            if free(x, bed.y, z) {
                return [f64::from(x) + 0.5, f64::from(bed.y), f64::from(z) + 0.5];
            }
        }
        [
            f64::from(bed.x) + 0.5,
            f64::from(bed.y) + 1.0,
            f64::from(bed.z) + 0.5,
        ]
    }

    /// Where a respawning player stands next to their bed, `None` when the
    /// bed is gone.
    pub(super) fn bed_respawn(&mut self, world: &mut ServerWorld) -> Option<[f64; 3]> {
        let bed = self.bed_spawn?;
        self.is_bed_at(bed, world)
            .then(|| self.stand_beside(bed, world))
    }

    /// The respawn position: beside the bed when it still stands, else the
    /// world spawn, in which case the bed is forgotten.
    pub(super) fn respawn_position(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<[f64; 3], SessionError> {
        if self.bed_spawn.is_none() {
            return Ok(world.spawn_point());
        }
        match self.bed_respawn(world) {
            Some(position) => Ok(position),
            None => {
                self.bed_spawn = None;
                self.say(BED_MISSING, false, out)?;
                Ok(world.spawn_point())
            }
        }
    }
}
