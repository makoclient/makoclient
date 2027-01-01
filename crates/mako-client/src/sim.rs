use anyhow::Result;
use glam::Vec3;
use mako_physics::{Aabb, Boat, Input, Player, TickOutput};
use mako_render::Camera;
use mako_world::{ColumnPos, World};

use crate::net::{PlayerUpdate, Teleport};

pub const TICK_SECONDS: f64 = 0.05;
const MAX_FRAME_SECONDS: f64 = 1.0;
const MAX_TICKS_PER_FRAME: u32 = 10;

pub enum Phase<'a> {
    Tick,
    Before(&'a mut Player, &'a mut World, &'a mut Input),
    /// Where the ridden vehicle is, for whoever moves it before its rider's tick.
    Vehicle(&'a mut Option<[f64; 3]>, &'a World),
    After(&'a TickOutput, &'a Player, &'a World),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mount {
    pub vehicle: i32,
    pub offset: f64,
    pub horse: bool,
    pub boat: bool,
}

pub struct Sim {
    pub player: Player,
    pub ride: Option<Mount>,
    /// Where the ridden vehicle really is when the client moves it itself (a dropped item flies
    /// between server updates); replaces the entity's server position as the seat anchor.
    pub ride_anchor: Option<[f64; 3]>,
    pub cleared: Vec<[i32; 3]>,
    boat: Option<(i32, Boat)>,
    paddle: f32,
    boat_boxes: Vec<Aabb>,
    accumulator: f64,
    active: bool,
}

pub fn camera_yaw(mc_yaw_degrees: f32) -> f32 {
    std::f32::consts::PI - mc_yaw_degrees.to_radians()
}

pub fn camera_pitch(mc_pitch_degrees: f32) -> f32 {
    -mc_pitch_degrees.to_radians()
}

impl Sim {
    pub fn new() -> Self {
        Self {
            player: Player::new(0.0, 0.0, 0.0, 0.0, 0.0),
            ride: None,
            ride_anchor: None,
            cleared: Vec::new(),
            boat: None,
            paddle: 0.0,
            boat_boxes: Vec::new(),
            accumulator: 0.0,
            active: false,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn spawn(&mut self, x: f64, y: f64, z: f64, yaw: f32, pitch: f32) {
        self.player.apply_server_position(x, y, z, yaw, pitch, 0);
        self.active = true;
        self.accumulator = 0.0;
    }

    pub fn teleport(&mut self, t: &Teleport) {
        self.player
            .apply_server_position(t.x, t.y, t.z, t.yaw, t.pitch, t.flags);
        self.active = true;
    }

    pub fn apply(&mut self, update: &PlayerUpdate) {
        match update {
            PlayerUpdate::Teleport(t) => self.teleport(t),
            PlayerUpdate::SetMotion([x, y, z]) => {
                self.player.motion_x = *x;
                self.player.motion_y = *y;
                self.player.motion_z = *z;
            }
            PlayerUpdate::AddMotion([x, y, z]) => {
                self.player.motion_x += *x;
                self.player.motion_y += *y;
                self.player.motion_z += *z;
            }
            PlayerUpdate::Abilities(abilities) => self.player.abilities = *abilities,
            PlayerUpdate::SprintFlag(sprinting) => self.player.sprinting = *sprinting,
            PlayerUpdate::ServerTeleport { pos, yaw, pitch } => {
                self.player.server_teleport(*pos, *yaw, *pitch);
            }
            PlayerUpdate::ServerMove(delta) => self.player.server_move_relative(*delta),
        }
    }

    pub fn deactivate(&mut self) {
        self.active = false;
        self.accumulator = 0.0;
    }

    pub fn respawn(&mut self, same_dimension: bool) {
        self.player = self.player.respawned();
        self.player.sprinting &= same_dimension;
        self.ride = None;
        self.deactivate();
    }

    pub fn set_gamemode(&mut self, gamemode: u8) {
        self.player.set_gamemode(gamemode);
    }

    pub fn place_feet_at(&mut self, position: Vec3) {
        self.player.apply_server_position(
            f64::from(position.x),
            f64::from(position.y),
            f64::from(position.z),
            self.player.yaw,
            self.player.pitch,
            0,
        );
    }

    pub fn ready(&self, world: &World) -> bool {
        let chunk = ColumnPos {
            x: mako_physics::floor_double(self.player.x) >> 4,
            z: mako_physics::floor_double(self.player.z) >> 4,
        };
        self.active && world.column(chunk).is_some()
    }

    pub fn tick(&mut self, world: &mut World, input: &Input) -> Option<TickOutput> {
        self.ready(world).then(|| self.move_player(world, input))
    }

    fn move_player(&mut self, world: &mut World, input: &Input) -> TickOutput {
        let anchor = match self.ride {
            Some(mount) if mount.boat => self
                .drive_boat(world, mount.vehicle)
                .map(|anchor| (anchor, mount.offset, false)),
            Some(mount) => world.entities.get(mount.vehicle).map(|e| {
                let (x, y, z) = e.smoothed_position();
                (
                    self.ride_anchor.unwrap_or([x, y, z]),
                    mount.offset,
                    mount.horse,
                )
            }),
            None => None,
        };
        if !self.ride.is_some_and(|mount| mount.boat) {
            self.boat = None;
        }
        let output = match anchor {
            Some((anchor, offset, horse)) => self.player.ride(world, input, anchor, offset, horse),
            None => self.player.tick(world, input),
        };
        self.paddle = output.steer.map_or(0.0, |steer| steer.forward);
        output
    }

    pub fn advance(
        &mut self,
        world: &mut World,
        dt: f32,
        input: &Input,
        mut each: impl FnMut(Phase) -> Result<()>,
    ) -> Result<()> {
        self.accumulator += f64::from(dt).clamp(0.0, MAX_FRAME_SECONDS);
        let mut due = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            due += 1;
        }
        for _ in 0..due.min(MAX_TICKS_PER_FRAME) {
            each(Phase::Tick)?;
            if self.ready(world) {
                let mut tick_input = *input;
                each(Phase::Before(&mut self.player, world, &mut tick_input))?;
                each(Phase::Vehicle(&mut self.ride_anchor, world))?;
                let output = self.move_player(world, &tick_input);
                each(Phase::After(&output, &self.player, world))?;
            }
        }
        Ok(())
    }

    fn drive_boat(&mut self, world: &mut World, vehicle: i32) -> Option<[f64; 3]> {
        let entity = world.entities.get(vehicle)?;
        let (smooth, on_ground) = (entity.smooth, entity.on_ground);
        let boat = match &mut self.boat {
            Some((id, boat)) if *id == vehicle => boat,
            slot => {
                let (_, boat) = slot.insert((
                    vehicle,
                    Boat::new(smooth.pos, smooth.yaw, smooth.motion, on_ground),
                ));
                boat
            }
        };
        if boat.pos != smooth.pos {
            boat.set_position(smooth.pos);
        }
        boat.motion = smooth.motion;
        boat.yaw = smooth.yaw;
        boat.tick(
            world,
            self.paddle,
            self.player.yaw,
            &mut self.boat_boxes,
            &mut self.cleared,
        );
        if let Some(smooth) = world.entities.smoothed_mut(vehicle) {
            smooth.pos = boat.pos;
            smooth.motion = boat.motion;
            smooth.yaw = boat.yaw;
        }
        Some(boat.rider_anchor())
    }

    pub fn alpha(&self) -> f64 {
        (self.accumulator / TICK_SECONDS).clamp(0.0, 1.0)
    }

    pub fn eye_position(&self) -> Vec3 {
        let (x, y, z) = self.player.interpolated_position(self.alpha());
        Vec3::new(x as f32, y as f32 + self.player.eye_height(), z as f32)
    }

    pub fn precise_eye(&self) -> glam::DVec3 {
        let (x, y, z) = self.player.interpolated_position(self.alpha());
        glam::DVec3::new(x, y + f64::from(self.player.eye_height()), z)
    }

    pub fn sync_camera(&self, camera: &mut Camera) {
        camera.set_eye(self.precise_eye());
        self.sync_angles(camera);
    }

    pub fn sync_angles(&self, camera: &mut Camera) {
        camera.yaw = camera_yaw(self.player.yaw);
        camera.pitch = camera_pitch(self.player.pitch);
    }
}

#[cfg(test)]
mod tests {
    use mako_physics::Abilities;

    use super::*;

    #[test]
    fn minecraft_yaw_zero_faces_plus_z_and_minus_ninety_faces_plus_x() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        camera.yaw = camera_yaw(0.0);
        assert!(camera.forward().z > 0.99);
        camera.yaw = camera_yaw(-90.0);
        assert!(camera.forward().x > 0.99);
    }

    #[test]
    fn pitch_down_is_negative_camera_pitch() {
        assert!(camera_pitch(45.0) < 0.0);
    }

    #[test]
    fn runs_whole_ticks_only_and_caps_catch_up() {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, mako_world::Column::empty());
        let mut sim = Sim::new();
        sim.spawn(0.5, 100.0, 0.5, 0.0, 0.0);
        let mut ticks = 0;
        let input = Input::default();
        sim.advance(&mut world, 0.12, &input, |phase| {
            ticks += u32::from(matches!(phase, Phase::After(..)));
            Ok(())
        })
        .unwrap();
        assert_eq!(ticks, 2);
        assert!((sim.alpha() - 0.4).abs() < 1e-6);
        sim.advance(&mut world, 10.0, &input, |phase| {
            ticks += u32::from(matches!(phase, Phase::After(..)));
            Ok(())
        })
        .unwrap();
        assert_eq!(ticks, 12);
        assert!((sim.alpha() - 0.4).abs() < 1e-6);
    }

    #[test]
    fn slow_frames_still_run_twenty_ticks_per_second() {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, mako_world::Column::empty());
        let mut sim = Sim::new();
        sim.spawn(0.5, 100.0, 0.5, 0.0, 0.0);
        let input = Input::default();
        let mut ticks = 0;
        for _ in 0..5 {
            sim.advance(&mut world, 0.2, &input, |phase| {
                ticks += u32::from(matches!(phase, Phase::After(..)));
                Ok(())
            })
            .unwrap();
        }
        assert!((19..=20).contains(&ticks), "{ticks}");
    }

    #[test]
    fn updates_apply_in_order() {
        let mut sim = Sim::new();
        sim.spawn(0.5, 64.0, 0.5, 0.0, 0.0);
        let teleport = Teleport {
            x: 1.0,
            y: 70.0,
            z: 1.0,
            yaw: 0.0,
            pitch: 0.0,
            flags: 0,
        };
        sim.apply(&PlayerUpdate::SetMotion([0.4, 0.36, -0.4]));
        sim.apply(&PlayerUpdate::AddMotion([0.1, 0.0, 0.0]));
        let p = &sim.player;
        assert_eq!((p.motion_x, p.motion_y, p.motion_z), (0.5, 0.36, -0.4));
        sim.apply(&PlayerUpdate::Teleport(teleport));
        let p = &sim.player;
        assert_eq!((p.motion_x, p.motion_y, p.motion_z), (0.0, 0.0, 0.0));
        sim.apply(&PlayerUpdate::SetMotion([0.0, 0.5, 0.0]));
        assert_eq!(sim.player.motion_y, 0.5);
    }

    #[test]
    fn respawn_starts_a_fresh_player_and_keeps_the_settings_and_the_sprint_flag() {
        let mut sim = Sim::new();
        sim.spawn(0.5, 64.0, 0.5, 0.0, 0.0);
        sim.player.sensitivity = 0.9;
        sim.player.motion_x = 0.4;
        sim.player.fall_distance = 3.0;
        sim.player.food_level = 4;
        sim.player.movement_speed.base = 0.3;
        sim.player.set_sprinting(true);
        sim.ride = Some(Mount {
            vehicle: 7,
            offset: 1.0,
            horse: false,
            boat: false,
        });
        sim.respawn(true);
        assert!(!sim.is_active());
        assert!(sim.ride.is_none());
        let p = &sim.player;
        assert_eq!(p.sensitivity, 0.9);
        assert_eq!((p.motion_x, p.fall_distance, p.food_level), (0.0, 0.0, 20));
        assert!(p.sprinting);
        assert_eq!(p.movement_speed, mako_physics::Attribute::movement_speed());
        sim.respawn(false);
        assert!(!sim.player.sprinting);
    }

    #[test]
    fn inactive_sim_does_not_tick() {
        let mut world = World::new();
        let mut sim = Sim::new();
        assert!(sim.tick(&mut world, &Input::default()).is_none());
    }

    #[test]
    fn gamemode_derives_flying_until_abilities_arrive() {
        let mut sim = Sim::new();
        sim.set_gamemode(1);
        assert!(sim.player.abilities.allow_flying);
        assert!(!sim.player.abilities.flying);
        assert!(!sim.player.spectator);
        sim.set_gamemode(3);
        assert!(sim.player.abilities.flying);
        assert!(sim.player.spectator);
        sim.set_gamemode(0);
        assert!(!sim.player.abilities.allow_flying);
        assert!(!sim.player.abilities.flying);
        assert!(!sim.player.spectator);
        assert_eq!(sim.player.abilities.fly_speed, 0.05);
        assert_eq!(sim.player.abilities.walk_speed, 0.1);
    }

    #[test]
    fn server_abilities_keep_the_spectator_flag() {
        let mut sim = Sim::new();
        sim.set_gamemode(3);
        sim.apply(&PlayerUpdate::Abilities(Abilities {
            invulnerable: true,
            flying: true,
            allow_flying: true,
            creative_mode: false,
            fly_speed: 0.05,
            walk_speed: 0.1,
        }));
        assert!(sim.player.spectator);
    }

    #[test]
    fn server_abilities_replace_the_gamemode_defaults() {
        let mut sim = Sim::new();
        sim.spawn(0.5, 64.0, 0.5, 0.0, 0.0);
        sim.set_gamemode(0);
        sim.apply(&PlayerUpdate::Abilities(Abilities {
            invulnerable: true,
            flying: true,
            allow_flying: true,
            creative_mode: false,
            fly_speed: 0.1,
            walk_speed: 0.2,
        }));
        let abilities = sim.player.abilities;
        assert!(abilities.invulnerable && abilities.flying && abilities.allow_flying);
        assert!(!abilities.creative_mode);
        assert_eq!((abilities.fly_speed, abilities.walk_speed), (0.1, 0.2));
    }
}
