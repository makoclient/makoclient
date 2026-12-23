use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::banner_look::BannerLook;
use crate::dragon::{DragonTrail, MOB_ENDER_DRAGON, wrap_degrees_f32};
use crate::inventory::ItemStack;
use crate::players::SkullOwner;
use crate::smoothing::Smoothed;

pub const MAX_ENTITIES: usize = 1 << 16;
pub const FLAG_BURNING: u8 = 0x01;
pub const FLAG_SNEAKING: u8 = 0x02;
const FLAG_SPRINTING: u8 = 0x08;
pub const FLAG_USING_ITEM: u8 = 0x10;
pub const FLAG_INVISIBLE: u8 = 0x20;
pub const EQUIPMENT_SLOTS: usize = 5;
pub const SLOT_HELD: usize = 0;
pub const SLOT_BOOTS: usize = 1;
pub const SLOT_LEGGINGS: usize = 2;
pub const SLOT_CHESTPLATE: usize = 3;
pub const SLOT_HELMET: usize = 4;
pub const SKIN_PART_CAPE: u8 = 0x01;
pub const SKIN_PARTS_ALL: u8 = 0x7f;

pub const META_SLOTS: usize = 24;
pub const META_HEALTH: usize = 6;
pub const META_CUSTOM_NAME: usize = 2;
pub const META_ALWAYS_NAME: usize = 3;
const META_OWNER: usize = 17;
pub const STAND_PARTS: usize = 6;
pub const OBJECT_ITEM: u8 = 2;
pub const OBJECT_ARMOR_STAND: u8 = 78;
pub const OBJECT_ITEM_FRAME: u8 = 71;
pub const OBJECT_FIREWORK: u8 = 76;
const META_FIREWORK_ITEM: usize = 8;
pub const DEFAULT_HEALTH: f32 = 20.0;
pub const STAND_DEFAULT_POSE: [[f32; 3]; STAND_PARTS] = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
    [-10.0, 0.0, -10.0],
    [-15.0, 0.0, 10.0],
    [-1.0, 0.0, -1.0],
    [1.0, 0.0, 1.0],
];

#[derive(Debug, Clone, PartialEq)]
pub enum MetaValue {
    Int(i32),
    Float(f32),
    Slot(Option<ItemStack>),
    Triple([f32; 3]),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    Player { uuid: u128 },
    Object { kind: u8, data: i32 },
    Mob { kind: u8 },
    Painting { motive: u8, direction: u8 },
    XpOrb { count: i16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl FixedPos {
    pub fn to_blocks(self) -> (f64, f64, f64) {
        (
            f64::from(self.x) / 32.0,
            f64::from(self.y) / 32.0,
            f64::from(self.z) / 32.0,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worn {
    pub item: u16,
    pub damage: i16,
    pub dye: Option<u32>,
    pub enchanted: bool,
    pub banner: Option<BannerLook>,
    pub skull_owner: Option<Arc<SkullOwner>>,
}

impl Worn {
    pub fn from_stack(stack: &ItemStack) -> Self {
        Self {
            item: stack.item,
            damage: stack.damage,
            dye: stack.dye,
            enchanted: stack.glints(),
            banner: BannerLook::from_item(stack.item, stack.damage, stack.raw_tag.as_deref()),
            skull_owner: stack.skull_owner.clone(),
        }
    }

    pub fn plain(item: u16) -> Self {
        Self {
            item,
            damage: 0,
            dye: None,
            enchanted: false,
            banner: None,
            skull_owner: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub kind: EntityKind,
    pub pos: FixedPos,
    pub yaw: i8,
    pub pitch: i8,
    pub head_yaw: i8,
    pub on_ground: bool,
    pub flags: u8,
    pub skin_parts: u8,
    pub equipment: [Option<Worn>; EQUIPMENT_SLOTS],
    pub count: u8,
    pub leash: Option<i32>,
    pub vehicle: Option<i32>,
    pub meta: [i32; META_SLOTS],
    pub max_health: Option<f32>,
    pub reported_health: Option<f32>,
    health_effect_ticks: [i32; 2],
    pub pose: [[f32; 3]; STAND_PARTS],
    pub velocity: [i16; 3],
    pub velocity_updates: u8,
    pub moves: u8,
    pub looks: u8,
    pub teleports: u8,
    pub head_looks: u8,
    pub bed: Option<[i32; 3]>,
    pub owner: Option<u128>,
    pub smooth: Smoothed,
    /// Which spawn put this entity in the world; every `Entities::spawn`
    /// gets a new number, also when the id is reused. Lets the client start
    /// fresh animation state for a respawned entity.
    pub spawn: u32,
    pub firework: Option<Arc<[u8]>>,
}

impl Entity {
    pub fn new(kind: EntityKind, pos: FixedPos, yaw: i8, pitch: i8) -> Self {
        Self {
            kind,
            pos,
            yaw,
            pitch,
            head_yaw: yaw,
            on_ground: false,
            flags: 0,
            skin_parts: 0,
            equipment: [const { None }; EQUIPMENT_SLOTS],
            count: 1,
            leash: None,
            vehicle: None,
            meta: default_meta(),
            max_health: None,
            reported_health: None,
            health_effect_ticks: [0; 2],
            pose: STAND_DEFAULT_POSE,
            velocity: [0; 3],
            velocity_updates: 0,
            moves: 0,
            looks: 0,
            teleports: 0,
            head_looks: 0,
            bed: None,
            owner: None,
            smooth: Smoothed::at(pos, yaw, pitch),
            spawn: 0,
            firework: None,
        }
    }

    pub fn meta_int(&self, index: usize) -> i32 {
        self.meta.get(index).copied().unwrap_or(0)
    }

    pub fn meta_float(&self, index: usize) -> f32 {
        f32::from_bits(self.meta_int(index) as u32)
    }

    pub fn health(&self) -> f32 {
        self.meta_float(META_HEALTH)
    }

    pub fn health_effects(&self) -> (bool, bool) {
        (
            self.health_effect_ticks[0] > 0,
            self.health_effect_ticks[1] > 0,
        )
    }

    pub fn is_baby(&self) -> bool {
        match self.kind {
            EntityKind::Mob { kind: 54 | 57 } => self.meta_int(12) & 0xff != 0,
            EntityKind::Mob { .. } => self.meta_int(12) < 0,
            _ => false,
        }
    }

    pub fn is_using_item(&self) -> bool {
        self.flags & FLAG_USING_ITEM != 0
    }

    pub fn yaw_degrees(&self) -> f32 {
        angle_degrees(self.yaw)
    }

    pub fn pitch_degrees(&self) -> f32 {
        angle_degrees(self.pitch)
    }

    pub fn head_yaw_degrees(&self) -> f32 {
        angle_degrees(self.head_yaw)
    }

    pub fn is_burning(&self) -> bool {
        self.flags & FLAG_BURNING != 0
    }

    pub fn is_sneaking(&self) -> bool {
        self.flags & FLAG_SNEAKING != 0
    }

    pub fn is_sprinting(&self) -> bool {
        self.flags & FLAG_SPRINTING != 0
    }

    pub fn is_invisible(&self) -> bool {
        self.flags & FLAG_INVISIBLE != 0
    }
}

pub fn parse_uuid(text: &str) -> Option<u128> {
    let mut value = 0u128;
    let mut digits = 0;
    for c in text.chars().filter(|&c| c != '-') {
        value = (value << 4) | u128::from(c.to_digit(16)?);
        digits += 1;
        if digits > 32 {
            return None;
        }
    }
    (digits == 32).then_some(value)
}

fn default_meta() -> [i32; META_SLOTS] {
    let mut meta = [0; META_SLOTS];
    meta[META_HEALTH] = DEFAULT_HEALTH.to_bits() as i32;
    meta
}

pub const PAINTING_TITLES: [&str; 26] = [
    "Kebab",
    "Aztec",
    "Alban",
    "Aztec2",
    "Bomb",
    "Plant",
    "Wasteland",
    "Pool",
    "Courbet",
    "Sea",
    "Sunset",
    "Creebet",
    "Wanderer",
    "Graham",
    "Match",
    "Bust",
    "Stage",
    "Void",
    "SkullAndRoses",
    "Wither",
    "Fighters",
    "Pointer",
    "Pigscene",
    "BurningSkull",
    "Skeleton",
    "DonkeyKong",
];

pub fn painting_motive(title: &str) -> Option<u8> {
    PAINTING_TITLES
        .iter()
        .position(|t| *t == title)
        .map(|i| i as u8)
}

pub fn angle_degrees(angle: i8) -> f32 {
    f32::from(angle) * 360.0 / 256.0
}

const MOB_PIG: u8 = 90;
/// Riders on riders that are still seated.
const MAX_STACK: usize = 64;

/// The id an Attach Entity packet uses for "nobody". Other negative ids are real: entity ids are
/// var ints on the wire, so ids above 2^31 arrive as negative `i32`s (antibot servers use them).
pub const NO_ENTITY: i32 = -1;

#[derive(Debug, Default)]
pub struct Entities {
    by_id: FxHashMap<i32, Entity>,
    trails: FxHashMap<i32, DragonTrail>,
    names: FxHashMap<i32, String>,
    riders: FxHashMap<i32, i32>,
    driven: Option<i32>,
    spawns: u32,
}

impl Entities {
    fn clear_rider_link(&mut self, rider_id: i32, vehicle: Option<i32>) {
        if let Some(old_v) = vehicle
            && self.riders.get(&old_v) == Some(&rider_id)
        {
            self.riders.remove(&old_v);
            if let Some((&other, _)) = self.by_id.iter().find(|(_, e)| e.vehicle == Some(old_v)) {
                self.riders.insert(old_v, other);
            }
        }
    }

    pub fn spawn(&mut self, id: i32, mut entity: Entity) -> bool {
        if self.by_id.len() >= MAX_ENTITIES && !self.by_id.contains_key(&id) {
            return false;
        }
        entity.smooth = Smoothed::at(entity.pos, entity.yaw, entity.pitch);
        entity.smooth.driven = self.driven == Some(id);
        self.spawns = self.spawns.wrapping_add(1);
        entity.spawn = self.spawns;
        let new_vehicle = entity.vehicle;
        self.trails.remove(&id);
        self.names.remove(&id);
        let replaced = self.by_id.insert(id, entity);
        if let Some(old) = replaced {
            self.clear_rider_link(id, old.vehicle);
        }
        if let Some(v) = new_vehicle {
            self.riders.insert(v, id);
        }
        true
    }

    pub fn remove(&mut self, id: i32) -> Option<Entity> {
        self.trails.remove(&id);
        self.names.remove(&id);
        let removed = self.by_id.remove(&id)?;
        self.clear_rider_link(id, removed.vehicle);
        Some(removed)
    }

    pub fn clear(&mut self) {
        self.trails.clear();
        self.names.clear();
        self.riders.clear();
        self.by_id.clear();
        self.driven = None;
    }

    pub fn get(&self, id: i32) -> Option<&Entity> {
        self.by_id.get(&id)
    }

    pub fn custom_name(&self, id: i32) -> Option<&str> {
        self.names.get(&id).map(String::as_str)
    }

    pub fn rider_of(&self, vehicle: i32) -> Option<(i32, &Entity)> {
        let &rider = self.riders.get(&vehicle)?;
        self.by_id
            .get(&rider)
            .filter(|e| e.vehicle == Some(vehicle))
            .map(|e| (rider, e))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&i32, &Entity)> {
        self.by_id.iter()
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn move_relative(&mut self, id: i32, delta: [i8; 3], on_ground: bool) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.pos.x = e.pos.x.wrapping_add(i32::from(delta[0]));
            e.pos.y = e.pos.y.wrapping_add(i32::from(delta[1]));
            e.pos.z = e.pos.z.wrapping_add(i32::from(delta[2]));
            e.on_ground = on_ground;
            e.moves = e.moves.wrapping_add(1);
            e.server_move(None);
        }
    }

    pub fn look(&mut self, id: i32, yaw: i8, pitch: i8, on_ground: bool) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.yaw = yaw;
            e.pitch = pitch;
            e.on_ground = on_ground;
            e.looks = e.looks.wrapping_add(1);
            e.server_move(Some([yaw, pitch]));
        }
    }

    pub fn teleport(&mut self, id: i32, pos: FixedPos, yaw: i8, pitch: i8, on_ground: bool) {
        let ridden = self.riders.contains_key(&id);
        if let Some(e) = self.by_id.get_mut(&id) {
            e.pos = pos;
            e.yaw = yaw;
            e.pitch = pitch;
            e.on_ground = on_ground;
            e.teleports = e.teleports.wrapping_add(1);
            e.server_teleport([yaw, pitch], ridden);
        }
    }

    pub fn lift_smoothed(&mut self, id: i32, dy: f64) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.lift_smoothed(dy);
        }
    }

    pub fn tick_smoothing(&mut self) {
        for (id, e) in &mut self.by_id {
            if e.kind
                == (EntityKind::Mob {
                    kind: MOB_ENDER_DRAGON,
                })
                && e.health() > 0.0
            {
                e.smooth.yaw = wrap_degrees_f32(e.smooth.yaw);
                self.trails
                    .entry(*id)
                    .or_default()
                    .record(e.smooth.yaw, e.smooth.pos[1]);
            }
            e.tick_smoothing();
            for ticks in &mut e.health_effect_ticks {
                *ticks = (*ticks - 1).max(0);
            }
        }
        self.seat_riders();
    }

    /// From the ground up, because a rider may carry another.
    fn seat_riders(&mut self) {
        for &lowest in self.riders.keys() {
            if self.by_id.get(&lowest).is_none_or(|e| e.vehicle.is_some()) {
                continue;
            }
            let mut vehicle = lowest;
            for _ in 0..MAX_STACK {
                let Some(&rider) = self.riders.get(&vehicle) else {
                    break;
                };
                // The client keeps the player on a pig from turning, but for the head.
                let on_pig = self
                    .by_id
                    .get(&vehicle)
                    .is_some_and(|e| matches!(e.kind, EntityKind::Mob { kind: MOB_PIG }));
                let at = self
                    .by_id
                    .get(&vehicle)
                    .zip(self.by_id.get(&rider))
                    .map(|(vehicle, rider)| crate::seats::seat(vehicle, rider));
                if let Some((at, e)) = at.zip(self.by_id.get_mut(&rider)) {
                    e.smooth.pos = at;
                    if on_pig && matches!(e.kind, EntityKind::Player { .. }) {
                        [e.smooth.yaw, e.smooth.pitch] = e.smooth.before.1;
                    }
                }
                vehicle = rider;
            }
        }
    }

    /// Puts an entity somewhere without a glide.
    pub fn place(&mut self, id: i32, pos: [f64; 3], yaw: f32, pitch: f32) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.place(pos, yaw, pitch);
        }
    }

    pub fn set_driven(&mut self, id: Option<i32>) {
        if self.driven == id {
            return;
        }
        for (old, driven) in [(self.driven, false), (id, true)] {
            if let Some(e) = old.and_then(|old| self.by_id.get_mut(&old)) {
                e.smooth.driven = driven;
            }
        }
        self.driven = id;
    }

    pub fn smoothed_mut(&mut self, id: i32) -> Option<&mut Smoothed> {
        self.by_id.get_mut(&id).map(|e| &mut e.smooth)
    }

    pub fn dragon_trail(&self, id: i32) -> Option<&DragonTrail> {
        self.trails.get(&id)
    }

    pub fn head_look(&mut self, id: i32, head_yaw: i8) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.head_yaw = head_yaw;
            e.head_looks = e.head_looks.wrapping_add(1);
        }
    }

    pub fn set_flags(&mut self, id: i32, flags: u8) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.flags = flags;
        }
    }

    pub fn set_bed(&mut self, id: i32, bed: Option<[i32; 3]>) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.bed = bed;
        }
    }

    pub fn set_max_health(&mut self, id: i32, max: f32) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.max_health = Some(max);
        }
    }

    pub fn set_health_effect(&mut self, id: i32, effect: u8, duration: i32) {
        let slot = match effect {
            19 => 0,
            20 => 1,
            _ => return,
        };
        if let Some(entity) = self.by_id.get_mut(&id) {
            entity.health_effect_ticks[slot] = duration.max(0);
        }
    }

    pub fn apply_meta(&mut self, id: i32, index: u8, value: MetaValue) {
        let Some(e) = self.by_id.get_mut(&id) else {
            return;
        };
        let index = usize::from(index);
        match value {
            MetaValue::Int(v) => {
                if let Some(slot) = e.meta.get_mut(index) {
                    *slot = v;
                }
            }
            MetaValue::Float(v) => {
                if index == META_HEALTH {
                    e.reported_health = Some(v);
                }
                if let Some(slot) = e.meta.get_mut(index) {
                    *slot = v.to_bits() as i32;
                }
            }
            MetaValue::Slot(stack) => {
                let held = match e.kind {
                    EntityKind::Object {
                        kind: OBJECT_ITEM, ..
                    } => index == 10,
                    EntityKind::Object {
                        kind: OBJECT_ITEM_FRAME,
                        ..
                    } => index == 8,
                    _ => false,
                };
                if matches!(
                    e.kind,
                    EntityKind::Object {
                        kind: OBJECT_FIREWORK,
                        ..
                    }
                ) && index == META_FIREWORK_ITEM
                {
                    e.firework = stack
                        .as_ref()
                        .and_then(|s| s.raw_tag.as_deref())
                        .map(Arc::from);
                }
                if held {
                    e.equipment[SLOT_HELD] = stack.as_ref().map(Worn::from_stack);
                    e.count = stack.as_ref().map_or(1, |s| s.count.max(1));
                }
            }
            MetaValue::Text(text) => {
                if index == META_OWNER && matches!(e.kind, EntityKind::Mob { kind: 95 | 98 }) {
                    e.owner = parse_uuid(&text);
                }
                if index == META_CUSTOM_NAME && self.by_id.contains_key(&id) {
                    if text.is_empty() {
                        self.names.remove(&id);
                    } else {
                        self.names.insert(id, text);
                    }
                }
            }
            MetaValue::Triple(angles) => {
                let part = index.wrapping_sub(11);
                let stand = matches!(
                    e.kind,
                    EntityKind::Object {
                        kind: OBJECT_ARMOR_STAND,
                        ..
                    }
                );
                if stand && part < STAND_PARTS {
                    e.pose[part] = angles;
                }
            }
        }
    }

    pub fn attach(&mut self, id: i32, holder: i32, leash: bool) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.leash = (leash && holder != NO_ENTITY).then_some(holder);
        }
    }

    pub fn set_vehicle(&mut self, id: i32, vehicle: i32) {
        let Some(e) = self.by_id.get_mut(&id) else {
            return;
        };
        let old_v = e.vehicle;
        let new_v = (vehicle != NO_ENTITY).then_some(vehicle);
        if old_v == new_v {
            return;
        }
        e.vehicle = new_v;
        self.clear_rider_link(id, old_v);
        if let Some(new_v) = new_v {
            self.riders.insert(new_v, id);
        }
    }

    pub fn set_skin_parts(&mut self, id: i32, parts: u8) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.skin_parts = parts;
        }
    }

    pub fn set_velocity(&mut self, id: i32, velocity: [i16; 3]) {
        if let Some(e) = self.by_id.get_mut(&id) {
            e.velocity = velocity;
            e.velocity_updates = e.velocity_updates.wrapping_add(1);
            e.server_velocity(velocity);
        }
    }

    pub fn set_equipment(&mut self, id: i32, slot: i16, worn: Option<Worn>) -> bool {
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        match self
            .by_id
            .get_mut(&id)
            .and_then(|e| e.equipment.get_mut(slot))
        {
            Some(place) => {
                *place = worn;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_rockets_item_tag_is_kept_for_its_burst() {
        let mut entities = Entities::default();
        let rocket = Entity::new(
            EntityKind::Object {
                kind: OBJECT_FIREWORK,
                data: 0,
            },
            FixedPos { x: 0, y: 0, z: 0 },
            0,
            0,
        );
        entities.spawn(1, rocket);
        let mut stack = ItemStack::new(401, 1, 0);
        stack.raw_tag = Some(vec![10, 0, 0, 0].into_boxed_slice());
        entities.apply_meta(1, 8, MetaValue::Slot(Some(stack.clone())));
        assert_eq!(
            entities.get(1).unwrap().firework.as_deref(),
            Some(&[10, 0, 0, 0][..])
        );
        entities.apply_meta(1, 7, MetaValue::Slot(Some(stack)));
        entities.apply_meta(1, 8, MetaValue::Slot(None));
        assert_eq!(entities.get(1).unwrap().firework, None);
    }

    use super::*;

    fn zombie_at(x: i32, y: i32, z: i32) -> Entity {
        Entity::new(EntityKind::Mob { kind: 54 }, FixedPos { x, y, z }, 64, -32)
    }

    #[test]
    fn fixed_point_positions_are_thirty_seconds() {
        let pos = FixedPos {
            x: 48,
            y: -16,
            z: 2048,
        };
        assert_eq!(pos.to_blocks(), (1.5, -0.5, 64.0));
    }

    #[test]
    fn byte_angles_map_to_degrees() {
        assert_eq!(angle_degrees(64), 90.0);
        assert_eq!(angle_degrees(-128), -180.0);
        let e = zombie_at(0, 0, 0);
        assert_eq!((e.yaw_degrees(), e.pitch_degrees()), (90.0, -45.0));
        assert_eq!(e.head_yaw_degrees(), 90.0);
    }

    #[test]
    fn moves_look_teleport_and_remove() {
        let mut entities = Entities::default();
        assert!(entities.spawn(7, zombie_at(32, 64 * 32, -32)));
        entities.move_relative(7, [16, -32, 127], true);
        let e = entities.get(7).unwrap();
        assert_eq!(
            e.pos,
            FixedPos {
                x: 48,
                y: 2016,
                z: 95
            }
        );
        assert!(e.on_ground);

        entities.look(7, -64, 10, false);
        entities.head_look(7, 5);
        let e = entities.get(7).unwrap();
        assert_eq!(
            (e.yaw, e.pitch, e.head_yaw, e.on_ground),
            (-64, 10, 5, false)
        );

        entities.set_flags(7, FLAG_SNEAKING);
        assert!(entities.get(7).unwrap().is_sneaking());
        entities.set_flags(7, FLAG_INVISIBLE);
        let e = entities.get(7).unwrap();
        assert!(e.is_invisible() && !e.is_sneaking());

        entities.teleport(7, FixedPos { x: 1, y: 2, z: 3 }, 0, 0, true);
        assert_eq!(entities.get(7).unwrap().pos, FixedPos { x: 1, y: 2, z: 3 });

        entities.move_relative(99, [1, 1, 1], true);
        assert!(entities.get(99).is_none());
        assert_eq!(entities.len(), 1);
        assert!(entities.remove(7).is_some());
        assert!(entities.is_empty());
    }

    #[test]
    fn equipment_is_stored_per_slot_and_rejects_bad_slots() {
        let mut entities = Entities::default();
        entities.spawn(3, zombie_at(0, 0, 0));
        let mut stack = ItemStack::new(298, 1, 0);
        stack.dye = Some(0x112233);
        assert!(entities.set_equipment(3, SLOT_HELMET as i16, Some(Worn::from_stack(&stack))));
        assert!(entities.set_equipment(3, SLOT_HELD as i16, Some(Worn::plain(276))));
        let e = entities.get(3).unwrap();
        assert_eq!(
            e.equipment[SLOT_HELMET].as_ref().unwrap().dye,
            Some(0x112233)
        );
        assert_eq!(e.equipment[SLOT_HELD].as_ref().unwrap().item, 276);
        assert!(e.equipment[SLOT_BOOTS].is_none());
        assert!(entities.set_equipment(3, SLOT_HELD as i16, None));
        assert!(entities.get(3).unwrap().equipment[SLOT_HELD].is_none());
        assert!(!entities.set_equipment(3, 5, None));
        assert!(!entities.set_equipment(3, -1, None));
        assert!(!entities.set_equipment(9, 0, None));
    }

    #[test]
    fn the_using_item_flag_is_bit_four() {
        let mut entities = Entities::default();
        entities.spawn(1, zombie_at(0, 0, 0));
        entities.set_flags(1, FLAG_USING_ITEM);
        assert!(entities.get(1).unwrap().is_using_item());
        entities.set_flags(1, FLAG_SNEAKING);
        assert!(!entities.get(1).unwrap().is_using_item());
    }

    #[test]
    fn velocity_updates_are_counted_even_when_unchanged() {
        let mut entities = Entities::default();
        entities.spawn(4, zombie_at(0, 0, 0));
        entities.set_velocity(4, [800, -400, 0]);
        entities.set_velocity(4, [800, -400, 0]);
        let e = entities.get(4).unwrap();
        assert_eq!((e.velocity, e.velocity_updates), ([800, -400, 0], 2));
        entities.set_velocity(9, [1, 1, 1]);
        assert!(entities.get(9).is_none());
    }

    #[test]
    fn moves_looks_and_teleports_are_counted() {
        let mut entities = Entities::default();
        entities.spawn(4, zombie_at(0, 0, 0));
        entities.move_relative(4, [0, 0, 0], false);
        entities.look(4, 1, 2, false);
        entities.look(4, 1, 2, false);
        entities.teleport(4, FixedPos { x: 1, y: 2, z: 3 }, 0, 0, true);
        let e = entities.get(4).unwrap();
        assert_eq!((e.moves, e.looks, e.teleports), (1, 2, 1));
    }

    #[test]
    fn respawning_an_id_replaces_the_entity() {
        let mut entities = Entities::default();
        entities.spawn(1, zombie_at(0, 0, 0));
        entities.spawn(1, zombie_at(32, 32, 32));
        assert_eq!(entities.len(), 1);
        assert_eq!(entities.get(1).unwrap().pos.x, 32);
    }

    #[test]
    fn store_is_bounded() {
        let mut entities = Entities::default();
        for id in 0..MAX_ENTITIES as i32 {
            assert!(entities.spawn(id, zombie_at(0, 0, 0)));
        }
        assert!(!entities.spawn(-1, zombie_at(0, 0, 0)));
        assert!(entities.spawn(0, zombie_at(32, 0, 0)));
        assert_eq!(entities.len(), MAX_ENTITIES);
    }
}

#[cfg(test)]
mod meta_tests {
    use super::*;

    fn at(kind: EntityKind) -> Entity {
        Entity::new(kind, FixedPos { x: 0, y: 0, z: 0 }, 0, 0)
    }

    #[test]
    fn health_effects_expire_and_are_removed_by_entity_id() {
        let mut entities = Entities::default();
        let player = Entity::new(
            EntityKind::Player { uuid: 1 },
            FixedPos { x: 0, y: 0, z: 0 },
            0,
            0,
        );
        assert!(entities.spawn(1, player.clone()));
        assert!(entities.spawn(2, player));
        entities.set_health_effect(1, 19, 2);
        entities.set_health_effect(1, 20, 40);
        assert_eq!(entities.get(1).unwrap().health_effects(), (true, true));
        assert_eq!(entities.get(2).unwrap().health_effects(), (false, false));
        entities.tick_smoothing();
        assert_eq!(entities.get(1).unwrap().health_effects(), (true, true));
        entities.tick_smoothing();
        assert_eq!(entities.get(1).unwrap().health_effects(), (false, true));
        entities.set_health_effect(1, 20, 0);
        assert_eq!(entities.get(1).unwrap().health_effects(), (false, false));
    }

    #[test]
    fn reported_health_is_only_known_after_the_server_sends_it() {
        let mut entities = Entities::default();
        entities.spawn(1, at(EntityKind::Player { uuid: 1 }));
        assert_eq!(entities.get(1).unwrap().reported_health, None);
        entities.apply_meta(1, 0, MetaValue::Int(0));
        assert_eq!(entities.get(1).unwrap().reported_health, None);
        entities.apply_meta(1, META_HEALTH as u8, MetaValue::Float(13.5));
        assert_eq!(entities.get(1).unwrap().reported_health, Some(13.5));
    }

    #[test]
    fn max_health_is_stored_per_entity_and_forgotten_with_it() {
        let mut entities = Entities::default();
        entities.spawn(1, at(EntityKind::Mob { kind: 64 }));
        assert_eq!(entities.get(1).unwrap().max_health, None);
        entities.set_max_health(1, 600.0);
        entities.set_max_health(9, 1.0);
        assert_eq!(entities.get(1).unwrap().max_health, Some(600.0));
        entities.remove(1);
        assert!(entities.get(1).is_none());
    }

    #[test]
    fn tamed_animals_keep_the_owner_uuid_from_text_metadata() {
        let mut entities = Entities::default();
        let at = FixedPos { x: 0, y: 0, z: 0 };
        entities.spawn(1, Entity::new(EntityKind::Mob { kind: 95 }, at, 0, 0));
        let text = |s: &str| MetaValue::Text(s.into());
        entities.apply_meta(1, 17, text("069a79f4-44e9-4726-a5be-fca90e38aaf5"));
        assert_eq!(
            entities.get(1).and_then(|e| e.owner),
            Some(0x069a79f444e94726a5befca90e38aaf5)
        );
        entities.apply_meta(1, 17, text("nonsense"));
        assert_eq!(entities.get(1).and_then(|e| e.owner), None);
        entities.apply_meta(1, 17, text("069a79f444e94726a5befca90e38aaf5"));
        assert!(entities.get(1).and_then(|e| e.owner).is_some());
    }

    #[test]
    fn health_defaults_to_twenty_and_follows_metadata() {
        let mut entities = Entities::default();
        entities.spawn(1, at(EntityKind::Mob { kind: 50 }));
        assert_eq!(entities.get(1).unwrap().health(), 20.0);
        entities.apply_meta(1, 6, MetaValue::Float(0.0));
        assert_eq!(entities.get(1).unwrap().health(), 0.0);
        entities.apply_meta(1, 99, MetaValue::Int(5));
        entities.apply_meta(9, 6, MetaValue::Float(1.0));
    }

    #[test]
    fn babies_use_the_age_byte_or_the_zombie_flag() {
        let mut entities = Entities::default();
        entities.spawn(1, at(EntityKind::Mob { kind: 90 }));
        entities.spawn(2, at(EntityKind::Mob { kind: 54 }));
        entities.apply_meta(1, 12, MetaValue::Int(-1));
        entities.apply_meta(2, 12, MetaValue::Int(1));
        assert!(entities.get(1).unwrap().is_baby());
        assert!(entities.get(2).unwrap().is_baby());
        entities.apply_meta(1, 12, MetaValue::Int(0));
        entities.apply_meta(2, 12, MetaValue::Int(0));
        assert!(!entities.get(1).unwrap().is_baby());
        assert!(!entities.get(2).unwrap().is_baby());
    }

    #[test]
    fn item_slots_and_stand_poses_only_apply_to_their_objects() {
        let mut entities = Entities::default();
        entities.spawn(
            1,
            at(EntityKind::Object {
                kind: OBJECT_ITEM,
                data: 0,
            }),
        );
        entities.spawn(
            2,
            at(EntityKind::Object {
                kind: OBJECT_ARMOR_STAND,
                data: 0,
            }),
        );
        entities.apply_meta(1, 10, MetaValue::Slot(Some(ItemStack::new(276, 1, 0))));
        entities.apply_meta(2, 10, MetaValue::Slot(Some(ItemStack::new(276, 1, 0))));
        assert_eq!(
            entities.get(1).unwrap().equipment[SLOT_HELD]
                .as_ref()
                .unwrap()
                .item,
            276
        );
        assert!(entities.get(2).unwrap().equipment[SLOT_HELD].is_none());
        entities.apply_meta(2, 11, MetaValue::Triple([1.0, 2.0, 3.0]));
        entities.apply_meta(1, 11, MetaValue::Triple([1.0, 2.0, 3.0]));
        assert_eq!(entities.get(2).unwrap().pose[0], [1.0, 2.0, 3.0]);
        assert_eq!(entities.get(1).unwrap().pose, STAND_DEFAULT_POSE);
    }

    #[test]
    fn burning_is_flag_zero_and_item_count_follows_the_slot() {
        let mut entities = Entities::default();
        entities.spawn(
            1,
            at(EntityKind::Object {
                kind: OBJECT_ITEM,
                data: 0,
            }),
        );
        entities.set_flags(1, 1);
        assert!(entities.get(1).unwrap().is_burning());
        entities.apply_meta(1, 10, MetaValue::Slot(Some(ItemStack::new(1, 17, 0))));
        assert_eq!(entities.get(1).unwrap().count, 17);
    }

    #[test]
    fn leashes_attach_and_detach() {
        let mut entities = Entities::default();
        entities.spawn(1, at(EntityKind::Mob { kind: 90 }));
        entities.attach(1, 7, true);
        assert_eq!(entities.get(1).unwrap().leash, Some(7));
        entities.attach(1, -1, false);
        assert_eq!(entities.get(1).unwrap().leash, None);
        entities.attach(1, 7, false);
        assert_eq!(entities.get(1).unwrap().leash, None);
    }

    #[test]
    fn riders_are_found_by_their_vehicle() {
        let mut entities = Entities::default();
        entities.spawn(1, at(EntityKind::Mob { kind: 54 }));
        entities.spawn(2, at(EntityKind::Object { kind: 10, data: 0 }));
        entities.spawn(3, at(EntityKind::Object { kind: 10, data: 0 }));
        assert!(entities.rider_of(2).is_none());
        entities.set_vehicle(1, 2);
        assert_eq!(entities.rider_of(2).map(|(id, _)| id), Some(1));
        entities.set_vehicle(1, 3);
        assert!(entities.rider_of(2).is_none());
        assert_eq!(entities.rider_of(3).map(|(id, _)| id), Some(1));
        entities.set_vehicle(1, -1);
        assert!(entities.rider_of(3).is_none());
        entities.set_vehicle(1, 2);
        entities.remove(1);
        assert!(entities.rider_of(2).is_none());
    }

    #[test]
    fn a_vehicle_with_a_negative_id_is_still_a_vehicle() {
        // Strafe's antibot seats the player in a boat with id 0xca7884ca (negative as an i32).
        let id = 0xca78_84ca_u32 as i32;
        let mut entities = Entities::default();
        entities.spawn(1, at(EntityKind::Mob { kind: 54 }));
        entities.spawn(id, at(EntityKind::Object { kind: 1, data: 0 }));
        entities.set_vehicle(1, id);
        assert_eq!(entities.rider_of(id).map(|(rider, _)| rider), Some(1));
        entities.attach(1, id, true);
        assert_eq!(entities.get(1).and_then(|e| e.leash), Some(id));
    }

    #[test]
    fn custom_names_follow_the_name_entry_and_the_entity() {
        let mut entities = Entities::default();
        entities.spawn(1, at(EntityKind::Mob { kind: 90 }));
        entities.apply_meta(1, 2, MetaValue::Text("Bob".into()));
        entities.apply_meta(1, 5, MetaValue::Text("other".into()));
        entities.apply_meta(9, 2, MetaValue::Text("ghost".into()));
        assert_eq!(entities.custom_name(1), Some("Bob"));
        assert_eq!(entities.custom_name(9), None);
        entities.apply_meta(1, 2, MetaValue::Text(String::new()));
        assert_eq!(entities.custom_name(1), None);
        entities.apply_meta(1, 2, MetaValue::Text("Bob".into()));
        entities.remove(1);
        assert_eq!(entities.custom_name(1), None);
    }

    #[test]
    fn painting_titles_map_to_their_index() {
        assert_eq!(painting_motive("Kebab"), Some(0));
        assert_eq!(painting_motive("DonkeyKong"), Some(25));
        assert_eq!(painting_motive("Nope"), None);
    }
}
