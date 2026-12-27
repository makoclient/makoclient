use crate::entities::{Entity, EntityKind, FixedPos, OBJECT_ARMOR_STAND, angle_degrees};

const LIVING_STEPS: u8 = 3;
const MINECART_STEPS: u8 = 5;
const BOAT_STEPS: u8 = 8;
const OBJECT_BOAT: u8 = 1;
const OBJECT_MINECART: u8 = 10;
const TELEPORT_KEEP_XZ: f64 = 0.03125;
const TELEPORT_KEEP_Y: f64 = 0.015625;
const VELOCITY_SCALE: f64 = 8000.0;
const BOAT_GROUND_DRAG: f64 = 0.5;
const BOAT_DRAG: f64 = 0.99;
const LIVING_DRAG: f64 = 0.98;
const LIVING_STOP: f64 = 0.005;
const GHAST_DRAG: f64 = 0.91_f32 as f64;
const GHAST_GROUND_DRAG: f64 = (0.6_f32 * 0.91) as f64;
const GHAST: u8 = 56;
const SQUID: u8 = 94;
const DRIVEN_STEPS: u8 = 3;
const DRIVEN_IGNORE_SQ: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Smoothed {
    pub pos: [f64; 3],
    /// Position, yaw and pitch at the start of the tick.
    pub before: ([f64; 3], [f32; 2]),
    /// Where the entity went by itself, before its vehicle took it along.
    pub walked: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    target: [f64; 3],
    target_yaw: f64,
    target_pitch: f64,
    steps: u8,
    velocity: [f64; 3],
    pub motion: [f64; 3],
    pub(crate) driven: bool,
}

impl Smoothed {
    pub fn at(pos: FixedPos, yaw: i8, pitch: i8) -> Self {
        let (x, y, z) = pos.to_blocks();
        let yaw = angle_degrees(yaw);
        let pitch = angle_degrees(pitch);
        Self {
            pos: [x, y, z],
            before: ([x, y, z], [yaw, pitch]),
            walked: [x, y, z],
            yaw,
            pitch,
            target: [x, y, z],
            target_yaw: f64::from(yaw),
            target_pitch: f64::from(pitch),
            steps: 0,
            velocity: [0.0; 3],
            motion: [0.0; 3],
            driven: false,
        }
    }
}

impl Smoothed {
    /// A boat that carries somebody goes where it is told at once, and stops there.
    fn jump(&mut self, to: [f64; 3], [yaw, pitch]: [f32; 2]) {
        self.pos = to;
        self.target = to;
        self.yaw = yaw;
        self.target_yaw = f64::from(yaw);
        self.pitch = pitch;
        self.target_pitch = f64::from(pitch);
        self.steps = 0;
        self.velocity = [0.0; 3];
        self.motion = [0.0; 3];
    }
}

fn wrap_degrees(angle: f64) -> f64 {
    let mut a = angle % 360.0;
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

fn update_steps(kind: EntityKind) -> u8 {
    match kind {
        EntityKind::Player { .. }
        | EntityKind::Mob { .. }
        | EntityKind::Object {
            kind: OBJECT_ARMOR_STAND,
            ..
        } => LIVING_STEPS,
        EntityKind::Object {
            kind: OBJECT_MINECART,
            ..
        } => MINECART_STEPS,
        EntityKind::Object {
            kind: OBJECT_BOAT, ..
        } => BOAT_STEPS,
        _ => 0,
    }
}

fn is_boat(kind: EntityKind) -> bool {
    matches!(
        kind,
        EntityKind::Object {
            kind: OBJECT_BOAT,
            ..
        }
    )
}

impl Entity {
    pub fn smoothed_position(&self) -> (f64, f64, f64) {
        let [x, y, z] = self.smooth.pos;
        (x, y, z)
    }

    pub(crate) fn server_update(
        &mut self,
        target: [f64; 3],
        look: Option<[i8; 2]>,
        teleport: bool,
    ) {
        let s = &mut self.smooth;
        let target_yaw = look.map_or(f64::from(s.yaw), |l| f64::from(angle_degrees(l[0])));
        let target_pitch = look.map_or(f64::from(s.pitch), |l| f64::from(angle_degrees(l[1])));
        if s.driven {
            if teleport {
                s.jump(target, [target_yaw as f32, target_pitch as f32]);
                return;
            }
            let d = [0, 1, 2].map(|i| target[i] - s.pos[i]);
            if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= DRIVEN_IGNORE_SQ {
                return;
            }
            s.target = target;
            s.target_yaw = target_yaw;
            s.target_pitch = target_pitch;
            s.steps = DRIVEN_STEPS;
            s.motion = s.velocity;
            return;
        }
        let steps = update_steps(self.kind);
        if steps == 0 {
            s.pos = target;
            s.target = target;
            s.yaw = target_yaw as f32;
            s.target_yaw = target_yaw;
            s.pitch = target_pitch as f32;
            s.target_pitch = target_pitch;
            s.steps = 0;
            return;
        }
        s.target = target;
        s.target_yaw = target_yaw;
        s.target_pitch = target_pitch;
        s.steps = steps;
        if is_boat(self.kind)
            || matches!(
                self.kind,
                EntityKind::Object {
                    kind: OBJECT_MINECART,
                    ..
                }
            )
        {
            s.motion = s.velocity;
        }
    }

    pub(crate) fn server_move(&mut self, look: Option<[i8; 2]>) {
        let (x, y, z) = self.pos.to_blocks();
        self.server_update([x, y, z], look, false);
    }

    pub(crate) fn server_teleport(&mut self, look: [i8; 2], ridden: bool) {
        let (x, y, z) = self.pos.to_blocks();
        let target = [x, y, z];
        let current = self.smooth.pos;
        let close = (current[0] - target[0]).abs() < TELEPORT_KEEP_XZ
            && (current[1] - target[1]).abs() < TELEPORT_KEEP_Y
            && (current[2] - target[2]).abs() < TELEPORT_KEEP_XZ;
        let target = if close { current } else { target };
        if ridden && is_boat(self.kind) {
            self.smooth.jump(target, look.map(angle_degrees));
        } else {
            self.server_update(target, Some(look), true);
        }
    }

    pub fn lift_smoothed(&mut self, dy: f64) {
        self.smooth.pos[1] += dy;
        self.smooth.target[1] += dy;
    }

    pub(crate) fn server_velocity(&mut self, velocity: [i16; 3]) {
        let v = velocity.map(|v| f64::from(v) / VELOCITY_SCALE);
        self.smooth.velocity = v;
        self.smooth.motion = v;
    }

    /// Puts the entity somewhere without a glide.
    pub(crate) fn place(&mut self, pos: [f64; 3], yaw: f32, pitch: f32) {
        let s = &mut self.smooth;
        s.before = (s.pos, [s.yaw, s.pitch]);
        s.pos = pos;
        s.walked = pos;
        s.yaw = yaw;
        s.pitch = pitch;
        s.steps = 0;
    }

    pub(crate) fn tick_smoothing(&mut self) {
        let s = &mut self.smooth;
        s.before = (s.pos, [s.yaw, s.pitch]);
        self.glide();
        self.smooth.walked = self.smooth.pos;
    }

    /// Living things lose their speed on the client too, but only these two move by it.
    fn drift(&mut self, gliding: bool) {
        let s = &mut self.smooth;
        if self.vehicle.is_some() {
            s.motion = [0.0; 3];
            return;
        }
        let drag = if gliding { 1.0 } else { LIVING_DRAG };
        s.motion = s.motion.map(|m| {
            let m = m * drag;
            if m.abs() < LIVING_STOP { 0.0 } else { m }
        });
        let slows = match self.kind {
            EntityKind::Mob { kind: SQUID } => 1.0,
            EntityKind::Mob { kind: GHAST } if self.on_ground => GHAST_GROUND_DRAG,
            EntityKind::Mob { kind: GHAST } => GHAST_DRAG,
            _ => return,
        };
        for (p, m) in s.pos.iter_mut().zip(&mut s.motion) {
            *p += *m;
            *m *= slows;
        }
        self.on_ground = false;
    }

    fn glide(&mut self) {
        let s = &mut self.smooth;
        if s.driven {
            return;
        }
        let gliding = s.steps > 0;
        if gliding {
            let n = f64::from(s.steps);
            for (p, t) in s.pos.iter_mut().zip(s.target) {
                *p += (t - *p) / n;
            }
            let turn = wrap_degrees(s.target_yaw - f64::from(s.yaw));
            s.yaw = (f64::from(s.yaw) + turn / n) as f32;
            s.pitch = (f64::from(s.pitch) + (s.target_pitch - f64::from(s.pitch)) / n) as f32;
            s.steps -= 1;
        } else if is_boat(self.kind) {
            for (p, m) in s.pos.iter_mut().zip(s.motion) {
                *p += m;
            }
            if self.on_ground {
                s.motion = s.motion.map(|m| m * BOAT_GROUND_DRAG);
            }
            s.motion = s.motion.map(|m| m * BOAT_DRAG);
        }
        if matches!(self.kind, EntityKind::Mob { .. }) {
            self.drift(gliding);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Entities, Entity, EntityKind, FixedPos};

    fn spawn(entities: &mut Entities, kind: EntityKind) {
        entities.spawn(1, Entity::new(kind, FixedPos { x: 0, y: 0, z: 0 }, 0, 0));
    }

    fn at(entities: &Entities) -> (f64, f64, f64) {
        entities.get(1).unwrap().smoothed_position()
    }

    #[test]
    fn living_entities_close_a_third_of_the_gap_each_tick() {
        let mut entities = Entities::default();
        spawn(&mut entities, EntityKind::Player { uuid: 1 });
        entities.move_relative(1, [96, 0, 0], true);
        assert_eq!(at(&entities).0, 0.0);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 1.0);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 2.0);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 3.0);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 3.0);
    }

    #[test]
    fn pitch_closes_a_third_of_the_gap_each_tick_like_yaw() {
        let mut entities = Entities::default();
        spawn(&mut entities, EntityKind::Mob { kind: 54 });
        entities.look(1, 0, 64, true);
        assert_eq!(entities.get(1).unwrap().smooth.pitch, 0.0);
        entities.tick_smoothing();
        assert_eq!(entities.get(1).unwrap().smooth.pitch, 30.0);
        entities.tick_smoothing();
        entities.tick_smoothing();
        assert_eq!(entities.get(1).unwrap().smooth.pitch, 90.0);
    }

    #[test]
    fn a_look_packet_restarts_the_three_steps() {
        let mut entities = Entities::default();
        spawn(&mut entities, EntityKind::Mob { kind: 54 });
        entities.move_relative(1, [96, 0, 0], true);
        entities.tick_smoothing();
        entities.look(1, 0, 0, true);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 1.0 + 2.0 / 3.0);
    }

    #[test]
    fn teleports_end_exactly_where_they_say() {
        let mut entities = Entities::default();
        spawn(&mut entities, EntityKind::Mob { kind: 54 });
        entities.teleport(1, FixedPos { x: 0, y: 64, z: 0 }, 0, 0, true);
        for _ in 0..3 {
            entities.tick_smoothing();
        }
        assert_eq!(at(&entities).1, 2.0);
        entities.teleport(1, FixedPos { x: 0, y: 64, z: 0 }, 0, 0, true);
        for _ in 0..3 {
            entities.tick_smoothing();
        }
        assert_eq!(at(&entities).1, 2.0);
        entities.teleport(1, FixedPos { x: 0, y: 0, z: 0 }, 0, 0, true);
        for _ in 0..3 {
            entities.tick_smoothing();
        }
        assert_eq!(at(&entities).1, 0.0);
    }

    #[test]
    fn objects_jump_minecarts_take_five_ticks_and_boats_eight() {
        let mut entities = Entities::default();
        spawn(&mut entities, EntityKind::Object { kind: 70, data: 1 });
        entities.move_relative(1, [32, 0, 0], false);
        assert_eq!(at(&entities).0, 1.0);

        spawn(&mut entities, EntityKind::Object { kind: 10, data: 0 });
        entities.move_relative(1, [32, 0, 0], false);
        for _ in 0..4 {
            entities.tick_smoothing();
        }
        assert!(at(&entities).0 < 1.0);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 1.0);

        spawn(&mut entities, EntityKind::Object { kind: 1, data: 0 });
        entities.move_relative(1, [32, 0, 0], false);
        for _ in 0..7 {
            entities.tick_smoothing();
        }
        assert!(at(&entities).0 < 1.0);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 1.0);
    }

    #[test]
    fn a_settled_empty_boat_drifts_with_its_velocity() {
        let mut entities = Entities::default();
        spawn(&mut entities, EntityKind::Object { kind: 1, data: 0 });
        entities.set_velocity(1, [800, 0, 0]);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 0.1);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 0.1 + 0.1 * 0.99);
    }

    #[test]
    fn a_boat_driven_by_the_local_player_ignores_small_moves_and_snaps_to_teleports() {
        let mut entities = Entities::default();
        spawn(&mut entities, EntityKind::Object { kind: 1, data: 0 });
        entities.set_driven(Some(1));
        entities.set_velocity(1, [800, 0, 0]);
        entities.move_relative(1, [16, 0, 0], false);
        entities.tick_smoothing();
        assert_eq!(at(&entities), (0.0, 0.0, 0.0));
        assert_eq!(entities.get(1).unwrap().smooth.motion, [0.1, 0.0, 0.0]);
        entities.teleport(1, FixedPos { x: 64, y: 0, z: 0 }, 0, 0, false);
        assert_eq!(at(&entities), (2.0, 0.0, 0.0));
        assert_eq!(entities.get(1).unwrap().smooth.motion, [0.0; 3]);
        entities.set_driven(None);
        entities.set_velocity(1, [800, 0, 0]);
        entities.tick_smoothing();
        assert_eq!(at(&entities).0, 2.1);
    }

    #[test]
    fn living_yaw_turns_the_short_way() {
        let mut entities = Entities::default();
        entities.spawn(
            1,
            Entity::new(
                EntityKind::Mob { kind: 54 },
                FixedPos { x: 0, y: 0, z: 0 },
                120,
                0,
            ),
        );
        entities.look(1, -120, 0, false);
        for _ in 0..3 {
            entities.tick_smoothing();
        }
        let yaw = entities.get(1).unwrap().smooth.yaw;
        assert!((yaw - 191.25).abs() < 1e-3 || (yaw + 168.75).abs() < 1e-3);
    }
}
