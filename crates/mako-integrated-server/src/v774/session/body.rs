//! A player's body as everybody sees it: the flags and the pose of its entity data, what it wears
//! and holds, and its swings. What goes out when is what a real host sent (Oracle traces runs
//! 52830430334 and 52835020315).

use mako_physics_v774::{BlockPhysicsTable, Pose};
use mako_protocol::v774::configuration::serverbound::ClientInformation;
use mako_protocol::v774::hud::clientbound::Animate;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::slot::Slot;
use mako_world_v774::InventoryState;

use super::{Output, PlayerMode, Session, SessionError};
use crate::v774::environment::{touches_water, water_above};
use crate::v774::mobs;
use crate::v774::world::ServerWorld;

const DATA_FLAGS: u8 = 0;
const DATA_POSE: u8 = 6;
const DATA_HEALTH: u8 = 9;
const DATA_SLEEPING_POS: u8 = 14;
const DATA_MAIN_HAND: u8 = 15;
const DATA_SKIN_PARTS: u8 = 16;

const BURNING: u8 = 0x01;
const SNEAKING: u8 = 0x02;
const SPRINTING: u8 = 0x08;
const SWIMMING: u8 = 0x10;
const INVISIBLE: u8 = 0x20;
const GLIDING: u8 = 0x80;

/// The hat among the parts of a skin (Wiki: "Java Edition protocol/Packets", Client Information).
const PART_HAT: u8 = 0x40;

const HOTBAR: usize = 36;
const CHEST: usize = 6;
pub(super) const OFF_HAND: usize = 45;

/// After a swing the others see the next one no sooner than this. A real host shows several of one
/// tick, and so do we up to the five that were tried.
const SWING_TICKS: u64 = 4;
const SWINGS_IN_A_TICK: u8 = 5;
const ANIMATE_MAIN_HAND: u8 = 0;
const ANIMATE_OFF_HAND: u8 = 3;

/// How a player wants to be seen. The default is what a client assumes when it hears nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Looks {
    skin_parts: u8,
    left_handed: bool,
}

impl Looks {
    pub(super) fn of(info: &ClientInformation) -> Self {
        Self {
            skin_parts: info.skin_parts,
            left_handed: info.main_hand == 0,
        }
    }

    pub fn hat(self) -> bool {
        self.skin_parts & PART_HAT != 0
    }
}

/// The part of a player's entity data that is about its body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    flags: u8,
    pose: Pose,
    health: f32,
    bed: Option<BlockPos>,
    looks: Looks,
}

impl Shown {
    /// What a client assumes about a player it just heard of. It is always told the health.
    pub const NOTHING: Self = Self {
        flags: 0,
        pose: Pose::Standing,
        health: f32::NAN,
        bed: None,
        looks: Looks {
            skin_parts: 0,
            left_handed: false,
        },
    };

    fn entries(&self, before: &Self) -> Vec<EntityDataEntry> {
        let mut entries = Vec::new();
        let mut add = |changed: bool, index: u8, value: EntityDataValue| {
            entries.extend(changed.then_some(EntityDataEntry { index, value }));
        };
        let byte = |bits: u8| EntityDataValue::Byte(bits.cast_signed());
        let (now, old) = (self.looks, before.looks);
        let hand = EntityDataValue::HumanoidArm(i32::from(!now.left_handed));
        let bed = EntityDataValue::OptionalBlockPos(self.bed);
        let health = EntityDataValue::Float(self.health);
        add(self.flags != before.flags, DATA_FLAGS, byte(self.flags));
        let pose = EntityDataValue::Pose(self.pose.id());
        add(self.pose != before.pose, DATA_POSE, pose);
        add(self.health != before.health, DATA_HEALTH, health);
        add(self.bed != before.bed, DATA_SLEEPING_POS, bed);
        add(now.left_handed != old.left_handed, DATA_MAIN_HAND, hand);
        let skin = byte(now.skin_parts);
        add(now.skin_parts != old.skin_parts, DATA_SKIN_PARTS, skin);
        entries
    }
}

/// What follows the player's keys, one tick later.
#[derive(Debug, Clone, Copy)]
pub(super) struct Body {
    flying: bool,
    swimming: bool,
    gliding: bool,
    pose: Pose,
    /// The tick of the last swing that was shown, and how many there were in it.
    swung: Option<(u64, u8)>,
    told: Shown,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            flying: false,
            swimming: false,
            gliding: false,
            pose: Pose::Standing,
            swung: None,
            told: Shown {
                health: super::super::vitals::MAX_HEALTH,
                ..Shown::NOTHING
            },
        }
    }
}

fn held_menu_slot(inventory: &InventoryState) -> usize {
    HOTBAR + usize::from(inventory.held_slot).min(8)
}

pub(super) fn equipment_of(inventory: &InventoryState) -> [&Slot; 6] {
    let slots = &inventory.player_slots;
    [held_menu_slot(inventory), OFF_HAND, 8, 7, CHEST, 5].map(|slot| &slots[slot])
}

impl Session {
    fn flags(&self) -> u8 {
        let flag = |on: bool, flag: u8| if on { flag } else { 0 };
        flag(self.vitals.fire > 0 && self.mode.mortal(), BURNING)
            | flag(self.sneaking, SNEAKING)
            | flag(self.sprinting, SPRINTING)
            | flag(self.body.swimming, SWIMMING)
            | flag(self.is_spectator(), INVISIBLE)
            | flag(self.body.gliding, GLIDING)
    }

    fn shown(&self) -> Shown {
        let bed = self.sleep.map(|sleep| sleep.head);
        let pose = match bed {
            Some(_) => Pose::Sleeping,
            None => self.body.pose,
        };
        Shown {
            flags: self.flags(),
            pose,
            health: self.vitals.health,
            bed,
            looks: self.looks,
        }
    }

    /// All of the entity data of the body, for somebody who hears of this player for the first time.
    pub fn whole_body(&self) -> SetEntityData {
        SetEntityData {
            entity_id: self.entity_id,
            entries: self.shown().entries(&Shown::NOTHING),
        }
    }

    pub fn looks_told(&self) -> Looks {
        self.body.told.looks
    }

    /// Everybody has just heard everything about the body.
    pub fn body_told(&mut self) {
        self.body.told = self.shown();
    }

    /// Tells everybody, the player too, what changed about the body and the attributes.
    pub fn tell_body(&mut self, out: &mut Output) -> Result<(), SessionError> {
        let now = self.shown();
        let entries = now.entries(&self.body.told);
        let changed = !entries.is_empty();
        if changed {
            self.body.told = now;
            let entity_id = self.entity_id;
            out.send_all(&SetEntityData { entity_id, entries })?;
        }
        self.tell_wear(out)?;
        self.tell_attributes(changed, out)
    }

    /// What the player holds in both hands and wears, in the order of Set Equipment: main hand, off
    /// hand, feet, legs, chest and head.
    pub fn equipment(&self) -> [&Slot; 6] {
        equipment_of(&self.inventory)
    }

    pub(super) fn swap_hands(&mut self, out: &mut Output) -> Result<(), SessionError> {
        if self.is_spectator() {
            return Ok(());
        }
        let held = held_menu_slot(&self.inventory);
        self.inventory.player_slots.swap(held, OFF_HAND);
        self.inventory.bump_state_id();
        self.send_slot_update(held, out)?;
        self.send_slot_update(OFF_HAND, out)
    }

    /// The others see an arm swing. A guest can ask for as many as it likes, so most of them are
    /// left out as a real host does.
    pub(super) fn swing(&mut self, hand: i32, out: &mut Output) -> Result<(), SessionError> {
        let animation = match hand {
            0 => ANIMATE_MAIN_HAND,
            1 => ANIMATE_OFF_HAND,
            _ => return Ok(()),
        };
        let count = match self.body.swung {
            Some((tick, count)) if tick == self.ticks => count,
            Some((tick, _)) if self.ticks.saturating_sub(tick) < SWING_TICKS => return Ok(()),
            _ => 0,
        };
        if count >= SWINGS_IN_A_TICK {
            return Ok(());
        }
        self.body.swung = Some((self.ticks, count + 1));
        let entity_id = self.entity_id;
        out.send_others(&Animate {
            entity_id,
            animation,
        })
    }

    pub(super) fn set_flying(&mut self, flying: bool) {
        self.body.flying = flying && self.mode == PlayerMode::Creative;
    }

    fn flying(&self) -> bool {
        self.body.flying || self.is_spectator()
    }

    pub(super) fn start_gliding(&mut self, world: &mut ServerWorld) {
        let height = self.body.pose.dimensions().height;
        let wet = touches_water(world, &self.config.blocks, self.position, height.into());
        self.body.gliding = self.can_glide() && !wet;
    }

    fn can_glide(&self) -> bool {
        let worn = &self.inventory.player_slots[CHEST];
        let name = u16::try_from(worn.item_id)
            .ok()
            .and_then(|id| self.config.items.name(id));
        !self.on_ground && !self.flying() && !worn.is_empty() && name == Some("minecraft:elytra")
    }

    /// Swimming, gliding and the pose for the next tick, by the rules of the player's own client
    /// (`mako-physics-v774`).
    pub fn tick_body(&mut self, world: &mut ServerWorld, table: &BlockPhysicsTable) {
        if self.vitals.dead {
            return;
        }
        self.body.flying &= self.mode == PlayerMode::Creative;
        let flying = self.flying();
        let blocks = self.config.blocks.clone();
        let at = self.position;
        let eyes = self.body.pose.dimensions();
        self.body.swimming = self.sprinting
            && !flying
            && touches_water(world, &blocks, at, eyes.height.into())
            && (self.body.swimming
                || (water_above(world, &blocks, at, 0.0)
                    && water_above(world, &blocks, at, eyes.eye_height.into())));
        self.body.gliding &= self.can_glide();
        let wanted = if self.body.swimming {
            Pose::Swimming
        } else if self.body.gliding {
            Pose::FallFlying
        } else if self.sneaking && !flying {
            Pose::Crouching
        } else {
            Pose::Standing
        };
        let mut fits = |pose: Pose| {
            let size = pose.dimensions();
            let size = (size.width.into(), size.height.into());
            mobs::fits(world, &blocks, table, at, size)
        };
        if self.is_spectator() || fits(wanted) {
            self.body.pose = wanted;
        } else if fits(Pose::Swimming) {
            let crouching = fits(Pose::Crouching);
            self.body.pose = if crouching {
                Pose::Crouching
            } else {
                Pose::Swimming
            };
        }
    }

    /// A new life begins on both feet.
    pub(super) fn new_body(&mut self) {
        self.sprinting = false;
        let told = self.body.told;
        self.body = Body {
            told,
            ..Body::default()
        };
    }
}
