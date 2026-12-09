use glam::DVec3;
use mako_physics_v774::{CollisionWorld, Input, MovePacket, Player, movement_flags};
use mako_protocol::v774::PlaySender;
use mako_protocol::v774::hud::clientbound::PlayerRotation;
use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::play::serverbound::{
    ClientTickEnd, MovePlayerPosRot, PlayerAbilities, PlayerInput,
};

const TICK_SECONDS: f32 = 0.05;
const MAX_TICKS_PER_FRAME: u32 = 5;
const FLY_TOGGLE_TICKS: u8 = 7;
const DEGREES_PER_PIXEL: f32 = 0.15 * 0.512;
const MAX_PITCH_DEGREES: f32 = 90.0;
const ABILITY_INVULNERABLE: i8 = 1 << 0;
const ABILITY_FLYING: i8 = 1 << 1;
const ABILITY_MAY_FLY: i8 = 1 << 2;
const ABILITY_INSTABUILD: i8 = 1 << 3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outgoing {
    Input(PlayerInput),
    Move(MovePacket),
    Abilities(PlayerAbilities),
    TickEnd(ClientTickEnd),
}

impl Outgoing {
    pub fn send(&self, sender: &PlaySender) -> Result<(), mako_protocol::Error> {
        match self {
            Self::Input(packet) => sender.send(packet),
            Self::Move(MovePacket::Pos(packet)) => sender.send(packet),
            Self::Move(MovePacket::PosRot(packet)) => sender.send(packet),
            Self::Move(MovePacket::Rot(packet)) => sender.send(packet),
            Self::Move(MovePacket::StatusOnly(packet)) => sender.send(packet),
            Self::Abilities(packet) => sender.send(packet),
            Self::TickEnd(packet) => sender.send(packet),
        }
    }
}

pub struct LocalPlayer {
    entity_id: i32,
    player: Player,
    previous: [f64; 3],
    positioned: bool,
    clock: f32,
    fly_timer: u8,
    jump_was_down: bool,
}

impl LocalPlayer {
    pub fn new() -> Self {
        Self {
            entity_id: -1,
            player: Player::new(0.0, 0.0, 0.0, 0.0, 0.0),
            previous: [0.0; 3],
            positioned: false,
            clock: 0.0,
            fly_timer: 0,
            jump_was_down: false,
        }
    }

    pub fn join(&mut self, entity_id: i32) {
        *self = Self::new();
        self.entity_id = entity_id;
    }

    pub fn entity_id(&self) -> i32 {
        self.entity_id
    }

    pub fn is_positioned(&self) -> bool {
        self.positioned
    }

    #[cfg(test)]
    fn player(&self) -> &Player {
        &self.player
    }

    pub fn yaw(&self) -> f32 {
        self.player.yaw
    }

    pub fn pitch(&self) -> f32 {
        self.player.pitch
    }

    pub fn eye(&self) -> DVec3 {
        let alpha = f64::from((self.clock / TICK_SECONDS).clamp(0.0, 1.0));
        let lerp = |from: f64, to: f64| from + (to - from) * alpha;
        DVec3::new(
            lerp(self.previous[0], self.player.position[0]),
            lerp(self.previous[1], self.player.position[1]) + f64::from(self.player.eye_height()),
            lerp(self.previous[2], self.player.position[2]),
        )
    }

    pub fn turn(&mut self, dx: f32, dy: f32) {
        self.player.yaw += dx * DEGREES_PER_PIXEL;
        self.player.pitch = (self.player.pitch + dy * DEGREES_PER_PIXEL)
            .clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES);
    }

    pub fn apply_position(&mut self, sync: &SyncPosition, out: &mut Vec<Outgoing>) {
        self.player.apply_sync_position(sync);
        self.previous = self.player.position;
        self.positioned = true;
        let [x, y, z] = self.player.position;
        out.push(Outgoing::Move(MovePacket::PosRot(MovePlayerPosRot {
            x,
            y,
            z,
            yaw: self.player.yaw,
            pitch: self.player.pitch,
            flags: movement_flags(false, false),
        })));
    }

    pub fn apply_rotation(&mut self, rotation: &PlayerRotation) {
        self.player.yaw = if rotation.relative_yaw {
            self.player.yaw + rotation.yaw
        } else {
            rotation.yaw
        };
        self.player.pitch = if rotation.relative_pitch {
            self.player.pitch + rotation.pitch
        } else {
            rotation.pitch
        };
    }

    pub fn apply_abilities(&mut self, flags: i8, flying_speed: f32, walking_speed: f32) {
        let abilities = &mut self.player.abilities;
        abilities.invulnerable = flags & ABILITY_INVULNERABLE != 0;
        abilities.may_fly = flags & ABILITY_MAY_FLY != 0;
        abilities.instabuild = flags & ABILITY_INSTABUILD != 0;
        abilities.flying = abilities.may_fly && flags & ABILITY_FLYING != 0;
        abilities.flying_speed = flying_speed;
        abilities.walking_speed = walking_speed;
    }

    pub fn apply_velocity(&mut self, entity_id: i32, velocity: [f64; 3]) {
        if entity_id == self.entity_id {
            self.player.velocity = velocity;
        }
    }

    pub fn set_food(&mut self, food: i32) {
        self.player.food_level = food;
    }

    pub fn advance(
        &mut self,
        dt: f32,
        input: Input,
        world: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        if !self.positioned {
            return;
        }
        self.clock += dt;
        let mut ticks = 0;
        while self.clock >= TICK_SECONDS {
            self.clock -= TICK_SECONDS;
            if ticks < MAX_TICKS_PER_FRAME {
                self.tick(input, world, out);
            }
            ticks += 1;
        }
    }

    fn tick(&mut self, input: Input, world: &impl CollisionWorld, out: &mut Vec<Outgoing>) {
        self.previous = self.player.position;
        self.update_flight(input, out);
        let tick = self.player.tick(input, world);
        if let Some(packet) = tick.input_packet {
            out.push(Outgoing::Input(packet));
        }
        if let Some(packet) = tick.move_packet {
            out.push(Outgoing::Move(packet));
        }
        out.push(Outgoing::TickEnd(tick.client_tick_end));
    }

    fn update_flight(&mut self, input: Input, out: &mut Vec<Outgoing>) {
        let abilities = &mut self.player.abilities;
        if self.fly_timer > 0 {
            self.fly_timer -= 1;
        }
        let jump_pressed = input.jump && !self.jump_was_down;
        self.jump_was_down = input.jump;
        let mut changed = false;
        if self.player.on_ground && abilities.flying {
            abilities.flying = false;
            changed = true;
        }
        if abilities.may_fly && jump_pressed && !self.player.swimming {
            if self.fly_timer == 0 {
                self.fly_timer = FLY_TOGGLE_TICKS;
            } else {
                abilities.flying = !abilities.flying;
                self.fly_timer = 0;
                changed = true;
            }
        }
        if changed {
            out.push(Outgoing::Abilities(PlayerAbilities {
                flags: if abilities.flying { ABILITY_FLYING } else { 0 },
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_physics_v774::{Aabb, BlockPhysics};

    use super::*;

    struct Flat {
        top: i32,
        loaded: bool,
    }

    impl CollisionWorld for Flat {
        fn block_physics(&self, _x: i32, y: i32, _z: i32) -> BlockPhysics {
            if y < self.top {
                BlockPhysics::SOLID
            } else {
                BlockPhysics::AIR
            }
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            if y < self.top {
                let (x, y, z) = (f64::from(x), f64::from(y), f64::from(z));
                out.push(Aabb::new(x, y, z, x + 1.0, y + 1.0, z + 1.0));
            }
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            self.loaded
        }
    }

    fn world() -> Flat {
        Flat {
            top: 64,
            loaded: true,
        }
    }

    fn sync(position: [f64; 3]) -> SyncPosition {
        SyncPosition {
            teleport_id: 7,
            position,
            motion: [0.0; 3],
            yaw: 90.0,
            pitch: 10.0,
            relative: 0,
        }
    }

    fn joined() -> (LocalPlayer, Vec<Outgoing>) {
        let mut local = LocalPlayer::new();
        local.join(5);
        let mut out = Vec::new();
        local.apply_position(&sync([0.5, 64.0, 0.5]), &mut out);
        (local, out)
    }

    fn move_packets(out: &[Outgoing]) -> usize {
        out.iter()
            .filter(|packet| matches!(packet, Outgoing::Move(_)))
            .count()
    }

    #[test]
    fn teleport_answers_with_a_position_packet() {
        let (local, out) = joined();
        assert!(local.is_positioned());
        assert_eq!(
            out,
            [Outgoing::Move(MovePacket::PosRot(MovePlayerPosRot {
                x: 0.5,
                y: 64.0,
                z: 0.5,
                yaw: 90.0,
                pitch: 10.0,
                flags: 0,
            }))]
        );
    }

    #[test]
    fn nothing_ticks_before_the_first_position() {
        let mut local = LocalPlayer::new();
        let mut out = Vec::new();
        local.advance(1.0, Input::default(), &world(), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn one_tick_end_per_fixed_step() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.advance(0.04, Input::default(), &world(), &mut out);
        assert!(out.is_empty());
        local.advance(0.04, Input::default(), &world(), &mut out);
        let ends = out
            .iter()
            .filter(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .count();
        assert_eq!(ends, 1);
        local.advance(0.1, Input::default(), &world(), &mut out);
        let ends = out
            .iter()
            .filter(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .count();
        assert_eq!(ends, 3);
    }

    #[test]
    fn long_frames_are_capped() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.advance(5.0, Input::default(), &world(), &mut out);
        let ends = out
            .iter()
            .filter(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .count();
        assert_eq!(ends, MAX_TICKS_PER_FRAME as usize);
    }

    #[test]
    fn input_packet_is_sent_only_when_the_keys_change() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        local.advance(0.05, forward, &world(), &mut out);
        local.advance(0.05, forward, &world(), &mut out);
        let inputs: Vec<_> = out
            .iter()
            .filter(|packet| matches!(packet, Outgoing::Input(_)))
            .collect();
        assert_eq!(inputs.len(), 1);
    }

    #[test]
    fn input_comes_before_movement_and_tick_end_comes_last() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        local.advance(0.05, forward, &world(), &mut out);
        assert!(matches!(out.first(), Some(Outgoing::Input(_))));
        assert!(matches!(out.last(), Some(Outgoing::TickEnd(_))));
        assert!(move_packets(&out) >= 1);
    }

    #[test]
    fn walking_moves_the_player_and_the_eye_follows() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        for _ in 0..10 {
            local.advance(0.05, forward, &world(), &mut out);
        }
        assert!(local.player().position[0] < 0.0);
        assert!(local.eye().y > local.player().position[1]);
    }

    #[test]
    fn unloaded_chunk_freezes_the_player() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let frozen = Flat {
            top: 64,
            loaded: false,
        };
        local.advance(0.05, Input::default(), &frozen, &mut out);
        assert_eq!(move_packets(&out), 0);
        assert_eq!(local.player().velocity, [0.0; 3]);
    }

    #[test]
    fn velocity_packet_only_applies_to_the_local_entity() {
        let (mut local, _) = joined();
        local.apply_velocity(6, [1.0, 2.0, 3.0]);
        assert_eq!(local.player().velocity, [0.0; 3]);
        local.apply_velocity(5, [1.0, 2.0, 3.0]);
        assert_eq!(local.player().velocity, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn abilities_flags_are_decoded() {
        let (mut local, _) = joined();
        local.apply_abilities(
            ABILITY_MAY_FLY | ABILITY_FLYING | ABILITY_INSTABUILD,
            0.1,
            0.2,
        );
        let abilities = local.player().abilities;
        assert!(abilities.may_fly && abilities.flying && abilities.instabuild);
        assert!(!abilities.invulnerable);
        assert_eq!(abilities.flying_speed, 0.1);
        assert_eq!(abilities.walking_speed, 0.2);
        local.apply_abilities(ABILITY_FLYING, 0.05, 0.1);
        assert!(!local.player().abilities.flying);
    }

    #[test]
    fn double_tap_jump_toggles_flight_and_tells_the_server() {
        let (mut local, _) = joined();
        local.apply_abilities(ABILITY_MAY_FLY, 0.05, 0.1);
        let mut out = Vec::new();
        let jump = Input {
            jump: true,
            ..Input::default()
        };
        let idle = Input::default();
        local.advance(0.05, jump, &world(), &mut out);
        local.advance(0.05, idle, &world(), &mut out);
        out.clear();
        local.advance(0.05, jump, &world(), &mut out);
        assert!(local.player().abilities.flying);
        assert!(out.contains(&Outgoing::Abilities(PlayerAbilities {
            flags: ABILITY_FLYING
        })));
    }

    #[test]
    fn relative_rotation_adds_and_absolute_replaces() {
        let (mut local, _) = joined();
        local.apply_rotation(&PlayerRotation {
            yaw: 10.0,
            relative_yaw: true,
            pitch: -5.0,
            relative_pitch: false,
        });
        assert_eq!(local.yaw(), 100.0);
        assert_eq!(local.pitch(), -5.0);
    }

    #[test]
    fn pitch_is_clamped_when_turning() {
        let (mut local, _) = joined();
        local.turn(0.0, 10_000.0);
        assert_eq!(local.pitch(), MAX_PITCH_DEGREES);
        local.turn(0.0, -100_000.0);
        assert_eq!(local.pitch(), -MAX_PITCH_DEGREES);
    }
}
