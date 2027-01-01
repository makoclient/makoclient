use mako_world::World;

use crate::player::{Effects, MovePacket, Player, TickOutput};
use crate::projectile::ProjectileKind;
use crate::rules::Ruleset;

const PASSENGER_OFFSET: f64 = -0.35;
const DROPPED_ITEM_SEAT: f64 = 0.25 * SEAT_OF_HEIGHT;
const SEAT_OF_HEIGHT: f64 = 0.75;
const JUMP_COOLDOWN: i32 = -10;
const JUMP_RAMP_TICKS: i32 = 10;
const JUMP_RAMP_STEP: f32 = 0.1;
const JUMP_PEAK: f32 = 0.8;
const JUMP_FADE: f32 = 2.0;
const JUMP_BOOST_SCALE: f32 = 100.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HorseJump {
    counter: i32,
    power: f32,
}

impl HorseJump {
    pub fn power(&self) -> f32 {
        self.power
    }

    pub(crate) fn dismount(&mut self) {
        self.power = 0.0;
    }

    fn tick(&mut self, was_jumping: bool, jumping: bool) -> Option<i32> {
        if self.counter < 0 {
            self.counter += 1;
            if self.counter == 0 {
                self.power = 0.0;
            }
        }
        if was_jumping && !jumping {
            self.counter = JUMP_COOLDOWN;
            return Some((self.power * JUMP_BOOST_SCALE) as i32);
        }
        if !was_jumping && jumping {
            self.counter = 0;
            self.power = 0.0;
        } else if was_jumping {
            self.counter += 1;
            self.power = if self.counter < JUMP_RAMP_TICKS {
                self.counter as f32 * JUMP_RAMP_STEP
            } else {
                JUMP_PEAK + JUMP_FADE / (self.counter - 9) as f32 * JUMP_RAMP_STEP
            };
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Steer {
    pub sideways: f32,
    pub forward: f32,
    pub jump: bool,
    pub sneak: bool,
}

pub fn mounted_offset(object_kind: Option<u8>, mob_kind: Option<u8>) -> f64 {
    match (object_kind, mob_kind) {
        (Some(1), _) => -0.3,
        (Some(10), _) => 0.0,
        // A dropped item (0.25 tall) seats its rider at 0.75 of its height like any entity without
        // a seat of its own, fitted to AstralMC's join check: the real client stands the rider
        // 0.1625 below the item (0.1875 - 0.35, the passenger offset).
        (Some(2), _) => DROPPED_ITEM_SEAT,
        (Some(kind), _) if ProjectileKind::of_object(kind).is_some() => {
            mako_world::object_size(kind)
                .map_or(0.0, |size| f64::from(size.height) * SEAT_OF_HEIGHT)
        }
        (_, Some(kind)) => {
            mako_world::mob_size(kind).map_or(0.0, |size| f64::from(size.height) * SEAT_OF_HEIGHT)
        }
        _ => 0.0,
    }
}

impl<R: Ruleset> Player<R> {
    pub fn ride(
        &mut self,
        world: &World,
        input: &crate::Input,
        anchor: [f64; 3],
        offset: f64,
        horse: bool,
    ) -> TickOutput {
        let was_jumping = self.jump_input;
        self.effects = Effects::of(&world.effects);
        self.motion_x = 0.0;
        self.motion_y = 0.0;
        self.motion_z = 0.0;
        if self.no_clip {
            self.on_ground = false;
        }
        self.head_yaw = self.yaw;
        self.prev_x = self.x;
        self.prev_y = self.y;
        self.prev_z = self.z;
        self.handle_water_movement(world);
        self.living_update(world, input, true);
        let horse_jump = if horse {
            self.horse_jump.tick(was_jumping, input.jump)
        } else {
            self.horse_jump.dismount();
            None
        };
        self.set_position(anchor[0], anchor[1] + offset + PASSENGER_OFFSET, anchor[2]);
        self.fall_distance = 0.0;
        TickOutput {
            abilities: None,
            sprint_action: None,
            sneak_action: None,
            horse_jump,
            packet: MovePacket::Look {
                yaw: self.yaw,
                pitch: self.pitch,
                on_ground: self.on_ground,
            },
            steer: Some(Steer {
                sideways: self.move_strafe * 0.98f32,
                forward: self.move_forward * 0.98f32,
                jump: input.jump,
                sneak: input.sneak,
            }),
        }
    }
}
