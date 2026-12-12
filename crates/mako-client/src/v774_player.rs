use std::collections::BTreeMap;
use std::sync::Arc;

use glam::DVec3;
use mako_physics_v774::dig::{self, DigBlock, DigState};
use mako_physics_v774::{
    Aabb, BlockHit, BlockKind, CollisionWorld, EntityHit, EntityUse, Input, InteractionPacket,
    Interactor, ItemCooldowns, ItemUser, MAIN_HAND, MovePacket, OFF_HAND, PickTarget, Player,
    Pusher, UseAction, UseContext, UseKey, WorldCollider, attack_knocks_back, entity_hit_point,
    movement_flags, pick_entity, raycast_block, view_vector,
};
use mako_protocol::v774::PlaySender;
use mako_protocol::v774::entities::clientbound::{
    RemoveMobEffect, UpdateAttributes, UpdateMobEffect,
};
use mako_protocol::v774::entities::serverbound::PlayerCommand;
use mako_protocol::v774::hud::clientbound::PlayerRotation;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::{SetExperience, SetHealth, SyncPosition};
use mako_protocol::v774::play::serverbound::{
    ClientCommand, ClientTickEnd, MovePlayerPosRot, PlayerAbilities, PlayerInput,
};
use mako_protocol::v774::session::PlayEvent;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::{
    AttributeInstance, ItemRegistry, RegistryLookups, ReportNames, Team, Tool, World,
    player_inventory_slot_to_menu_index, sizes,
};
use rustc_hash::FxHashMap;

use crate::v774_item_use::{self, HeldUse};

const TICK_SECONDS: f32 = 0.05;
const MAX_TICKS_PER_FRAME: u32 = 5;
const FLY_TOGGLE_TICKS: u8 = 7;
const MAX_PITCH_DEGREES: f32 = 90.0;
const ABILITY_INVULNERABLE: i8 = 1 << 0;
const ABILITY_FLYING: i8 = 1 << 1;
const ABILITY_MAY_FLY: i8 = 1 << 2;
const ABILITY_INSTABUILD: i8 = 1 << 3;
// Player Command actions since 1.21.6 (sneaking moved into Player Input).
const COMMAND_START_SPRINTING: i32 = 1;
const COMMAND_STOP_SPRINTING: i32 = 2;
// Entity data indices of the player's own entity (Entity, then Player).
const METADATA_AIR_SUPPLY: u8 = 1;
const METADATA_FROZEN_TICKS: u8 = 7;
const METADATA_ADDITIONAL_HEARTS: u8 = 17;
/// Living entity flags; bit 0 is "hand active" (an item in use).
const METADATA_LIVING_FLAGS: u8 = 8;
const ATTACK_READY_MIN_PERIOD: f32 = 5.0;
/// Id of the movement speed modifier vanilla adds while sprinting.
const SPRINTING_MODIFIER: &str = "minecraft:sprinting";
const LIVING_FLAG_HAND_ACTIVE: u8 = 0x01;
pub const MAX_AIR_SUPPLY: i32 = 300;
const DEFAULT_MAX_HEALTH: f32 = 20.0;
const EFFECT_FLAG_AMBIENT: u8 = 0x01;
const GAME_EVENT_CHANGE_GAME_MODE: u8 = 3;
const EFFECT_FLAG_ICON: u8 = 0x04;
const EFFECT_INFINITE: i32 = -1;

/// A mob effect on the local player as the Update Mob Effect packet describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveEffect {
    pub amplifier: i32,
    /// Ticks left, counted down by the client; -1 never runs out.
    pub duration: i32,
    pub ambient: bool,
    pub show_icon: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outgoing {
    Input(PlayerInput),
    Move(MovePacket),
    Abilities(PlayerAbilities),
    TickEnd(ClientTickEnd),
    Interact(InteractionPacket),
    Command(ClientCommand),
    PlayerCommand(PlayerCommand),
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
            Self::Interact(InteractionPacket::Attack(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::Swing(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::Action(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::UseItemOn(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::UseItem(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::HeldSlot(packet)) => sender.send(packet),
            Self::Command(packet) => sender.send(packet),
            Self::PlayerCommand(packet) => sender.send(packet),
        }
    }
}

/// Item tools and the names of the attribute and effect registries, which
/// vanilla servers never send, read once from the player's own reports.
#[derive(Debug, Default)]
struct DigData {
    item_names: Vec<Box<str>>,
    tools: FxHashMap<Box<str>, Tool>,
    /// Items with a held use (food, bows, shields) or non-default `use_effects`.
    uses: FxHashMap<Box<str>, HeldUse>,
    attributes: ReportNames,
    effects: ReportNames,
}

impl DigData {
    #[cfg(not(test))]
    fn shared() -> Arc<Self> {
        static SHARED: std::sync::OnceLock<Arc<DigData>> = std::sync::OnceLock::new();
        SHARED.get_or_init(|| Arc::new(Self::load())).clone()
    }

    #[cfg(test)]
    fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }

    #[cfg(not(test))]
    fn load() -> Self {
        use crate::v774_game::VERSION_ID;
        let dir = match mako_assets::MinecraftDir::locate() {
            Ok(dir) => dir,
            Err(error) => {
                log::warn!("dig speeds use bare hands: {error:#}");
                return Self::default();
            }
        };
        let items = match dir
            .items_report_path(VERSION_ID)
            .map(|path| ItemRegistry::from_file(&path))
        {
            Some(Ok(items)) => items,
            Some(Err(error)) => {
                log::warn!("dig speeds use bare hands: {error}");
                ItemRegistry::empty()
            }
            None => {
                log::warn!("dig speeds use bare hands: no items report for {VERSION_ID}");
                ItemRegistry::empty()
            }
        };
        let names = dir.registries_report_path(VERSION_ID).map(|path| {
            ReportNames::from_file(&path, &["minecraft:attribute", "minecraft:mob_effect"])
        });
        let (attributes, effects) = match names {
            Some(Ok(mut names)) if names.len() == 2 => {
                let effects = names.pop().unwrap_or_default();
                (names.pop().unwrap_or_default(), effects)
            }
            Some(Err(error)) => {
                log::warn!("dig attributes and effects are off: {error}");
                Default::default()
            }
            _ => Default::default(),
        };
        Self::new(&items, attributes, effects)
    }

    fn new(items: &ItemRegistry, attributes: ReportNames, effects: ReportNames) -> Self {
        let mut item_names = Vec::with_capacity(items.item_count());
        let mut tools = FxHashMap::default();
        let mut uses = FxHashMap::default();
        for index in 0..items.item_count() {
            let Some(item) = u16::try_from(index)
                .ok()
                .and_then(|index| items.item(index))
            else {
                break;
            };
            item_names.push(item.name.as_str().into());
            if let Some(tool) = &item.tool {
                tools.insert(item.name.as_str().into(), tool.clone());
            }
            let held_use = v774_item_use::default_use(&item.name, &item.components);
            if held_use != HeldUse::default() {
                uses.insert(item.name.as_str().into(), held_use);
            }
        }
        Self {
            item_names,
            tools,
            uses,
            attributes,
            effects,
        }
    }

    fn item_name<'a>(&'a self, item_id: i32, lookups: &'a RegistryLookups) -> Option<&'a str> {
        lookups.item_name(item_id).or_else(|| {
            let index = usize::try_from(item_id).ok()?;
            self.item_names.get(index).map(|name| name.as_ref())
        })
    }

    fn tool(&self, item_id: i32, lookups: &RegistryLookups) -> Option<&Tool> {
        self.tools.get(self.item_name(item_id, lookups)?)
    }

    /// What holding the use key does with `slot`.
    fn held_use(&self, slot: &Slot, lookups: &RegistryLookups) -> HeldUse {
        if slot.is_empty() {
            return HeldUse::default();
        }
        let base = self
            .item_name(slot.item_id, lookups)
            .and_then(|name| self.uses.get(name))
            .copied()
            .unwrap_or_default();
        v774_item_use::patched(base, slot)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DigEffects {
    haste: u8,
    conduit_power: u8,
    mining_fatigue: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VitalSigns {
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
}

pub struct LocalPlayer {
    entity_id: i32,
    player: Player,
    previous: [f64; 3],
    positioned: bool,
    clock: f32,
    fly_timer: u8,
    jump_was_down: bool,
    interactor: Interactor,
    attack_held: bool,
    item_user: ItemUser,
    use_down: bool,
    /// What the use key does with the main-hand stack.
    held_use: HeldUse,
    /// The main-hand stack at the end of the last tick. A change restarts the attack charge.
    held: Slot,
    offhand: Slot,
    offhand_use: HeldUse,
    /// The off hand holds the item in use.
    using_offhand: bool,
    cooldowns: ItemCooldowns,
    vitals: VitalSigns,
    xp_progress: f32,
    xp_level: i32,
    dead: bool,
    game_mode: i8,
    hardcore: bool,
    sent_sprinting: bool,
    dig_data: Arc<DigData>,
    dig_state: DigState,
    dig_effects: DigEffects,
    armor: f32,
    max_health: f32,
    absorption: f32,
    air: i32,
    frozen_ticks: i32,
    eyes_in_water: bool,
    status: BTreeMap<i32, ActiveEffect>,
    /// Entities close enough to push the player, gathered once a frame.
    pushers: Vec<Pusher>,
}

/// Entities further than this on x or z cannot reach the player's box.
const PUSH_REACH: f64 = 4.0;
const GAME_MODE_SPECTATOR: i8 = 3;
const PLAYER_SPECTATOR: i32 = 3;
const LIVING_HEALTH: u8 = 9;
// Team collision rules in protocol order (Minecraft Wiki, Scoreboard: collisionRule).
const COLLISION_NEVER: i32 = 1;
const PUSH_OTHER_TEAMS: i32 = 2;
const PUSH_OWN_TEAM: i32 = 3;

/// Whether two players on `mine` and `theirs` push each other: either team's
/// rule can forbid it.
pub fn teams_collide(mine: Option<&Team>, theirs: Option<&Team>) -> bool {
    let same = matches!((mine, theirs), (Some(a), Some(b)) if a.name == b.name);
    [mine, theirs].into_iter().flatten().all(|team| {
        !matches!(
            (team.collision_rule, same),
            (COLLISION_NEVER, _) | (PUSH_OTHER_TEAMS, true) | (PUSH_OWN_TEAM, false)
        )
    })
}

impl LocalPlayer {
    /// Collects the entities that push the player this frame: living mobs,
    /// players outside spectator mode whose teams collide, boats and
    /// minecarts, near the player. Nothing pushes a spectator or a rider.
    pub fn gather_pushers(&mut self, world: &World, local_name: &str) {
        self.pushers.clear();
        if self.game_mode == GAME_MODE_SPECTATOR || !self.positioned {
            return;
        }
        let [px, _, pz] = self.player.position;
        let board = &world.ui.scoreboard;
        let mut mine = None;
        for entity in world.entities.iter() {
            if entity.passengers.contains(&self.entity_id) {
                self.pushers.clear();
                return;
            }
            let [x, y, z] = entity.position;
            if entity.id == self.entity_id
                || (x - px).abs() > PUSH_REACH
                || (z - pz).abs() > PUSH_REACH
            {
                continue;
            }
            let Some(name) = world.registries.entity_type_name(entity.kind) else {
                continue;
            };
            if !sizes::pushes_player(name) {
                continue;
            }
            let Some(size) = sizes::entity_size(name) else {
                continue;
            };
            if matches!(entity.metadata.get(&LIVING_HEALTH), Some(EntityDataValue::Float(h)) if *h <= 0.0)
            {
                continue;
            }
            if name == "minecraft:player"
                && let Some(info) = world.players.get(entity.uuid)
            {
                if info.game_mode == PLAYER_SPECTATOR {
                    continue;
                }
                let mine = *mine.get_or_insert_with(|| board.team_of(local_name));
                if !teams_collide(mine, board.team_of(&info.name)) {
                    continue;
                }
            }
            self.pushers.push(Pusher {
                x,
                z,
                bounds: Aabb::from_feet(x, y, z, size.width, size.height),
            });
        }
    }

    pub fn new() -> Self {
        Self {
            entity_id: -1,
            player: Player::new(0.0, 0.0, 0.0, 0.0, 0.0),
            previous: [0.0; 3],
            positioned: false,
            clock: 0.0,
            fly_timer: 0,
            jump_was_down: false,
            interactor: Interactor::new(),
            attack_held: false,
            item_user: ItemUser::new(),
            use_down: false,
            held_use: HeldUse::default(),
            held: Slot::empty(),
            offhand: Slot::empty(),
            offhand_use: HeldUse::default(),
            using_offhand: false,
            cooldowns: ItemCooldowns::new(),
            vitals: VitalSigns::default(),
            xp_progress: 0.0,
            xp_level: 0,
            dead: false,
            game_mode: 0,
            hardcore: false,
            sent_sprinting: false,
            dig_data: DigData::shared(),
            dig_state: DigState::default(),
            dig_effects: DigEffects::default(),
            armor: 0.0,
            max_health: DEFAULT_MAX_HEALTH,
            absorption: 0.0,
            air: MAX_AIR_SUPPLY,
            frozen_ticks: 0,
            eyes_in_water: false,
            status: BTreeMap::new(),
            pushers: Vec::new(),
        }
    }

    pub fn join(&mut self, entity_id: i32, game_mode: i8, hardcore: bool) {
        let dig_data = self.dig_data.clone();
        *self = Self::new();
        self.dig_data = dig_data;
        self.entity_id = entity_id;
        self.game_mode = game_mode;
        self.hardcore = hardcore;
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

    pub fn position(&self) -> [f64; 3] {
        self.player.position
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

    /// Turns by whole degrees; the caller applies mouse sensitivity.
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.player.yaw += yaw;
        self.player.pitch =
            (self.player.pitch + pitch).clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES);
    }

    pub fn sprinting(&self) -> bool {
        self.player.sprinting
    }

    pub fn crouching(&self) -> bool {
        self.player.crouching
    }

    /// Blocks moved over the last tick: horizontal, vertical.
    pub fn tick_motion(&self) -> (f64, f64) {
        let [x, y, z] = self.player.position;
        let [px, py, pz] = self.previous;
        ((x - px).hypot(z - pz), y - py)
    }

    pub fn flying(&self) -> bool {
        self.player.abilities.flying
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

    pub fn apply_health(&mut self, packet: &SetHealth) {
        self.player.food_level = packet.food;
        self.vitals = VitalSigns {
            health: packet.health,
            food: packet.food,
            saturation: packet.saturation,
        };
        let dead = packet.health <= 0.0;
        if dead && !self.dead {
            // Death interrupts digging silently: the death screen owns the
            // mouse and the server ignores actions while the player is dead.
            self.attack_held = false;
            let _ = self.interactor.release_attack();
            self.use_down = false;
            self.item_user.stop();
        }
        self.dead = dead;
    }

    #[cfg(test)]
    pub fn is_dead(&self) -> bool {
        self.dead
    }

    pub fn vitals(&self) -> VitalSigns {
        self.vitals
    }

    pub fn apply_experience(&mut self, packet: &SetExperience) {
        self.xp_progress = packet.progress.clamp(0.0, 1.0);
        self.xp_level = packet.level.max(0);
    }

    /// The armor points shown in the HUD: the minecraft:armor attribute, rounded down.
    pub fn armor_points(&self) -> i32 {
        self.armor.floor().max(0.0) as i32
    }

    /// The absorption hearts from entity data, in points, rounded up.
    pub fn absorption_points(&self) -> i32 {
        self.absorption.ceil().max(0.0) as i32
    }

    pub fn air_supply(&self) -> i32 {
        self.air
    }

    pub fn frozen_ticks(&self) -> i32 {
        self.frozen_ticks
    }

    pub fn eyes_in_water(&self) -> bool {
        self.eyes_in_water
    }

    pub fn max_health(&self) -> f32 {
        self.max_health
    }

    /// Active mob effects by registry name, in id order.
    pub fn status_effects(&self) -> impl Iterator<Item = (&str, ActiveEffect)> + '_ {
        self.status
            .iter()
            .filter_map(|(id, effect)| Some((self.dig_data.effects.name(*id)?, *effect)))
    }

    pub fn has_effect(&self, name: &str) -> bool {
        self.status_effects().any(|(effect, _)| effect == name)
    }

    pub fn xp_progress(&self) -> f32 {
        self.xp_progress
    }

    pub fn xp_level(&self) -> i32 {
        self.xp_level
    }

    pub fn game_mode(&self) -> i8 {
        self.game_mode
    }

    pub fn hardcore(&self) -> bool {
        self.hardcore
    }

    pub fn selected_slot(&self) -> i16 {
        self.interactor.selected_slot()
    }

    pub fn apply_held_slot(&mut self, slot: i32) {
        self.interactor.server_slot(slot);
    }

    pub fn apply_event(&mut self, event: &PlayEvent, out: &mut Vec<Outgoing>) -> bool {
        match event {
            PlayEvent::Position(sync) => self.apply_position(sync, out),
            PlayEvent::PlayerRotation(rotation) => self.apply_rotation(rotation),
            PlayEvent::Abilities(abilities) => self.apply_abilities(
                abilities.flags,
                abilities.flying_speed,
                abilities.walking_speed,
            ),
            PlayEvent::EntityMotion(motion) => {
                self.apply_velocity(motion.entity_id, motion.velocity.0)
            }
            PlayEvent::Health(health) => self.apply_health(health),
            PlayEvent::Experience(experience) => self.apply_experience(experience),
            PlayEvent::HeldSlot(slot) => self.apply_held_slot(*slot),
            PlayEvent::Attributes(packet) if packet.entity_id == self.entity_id => {
                self.apply_attributes(packet)
            }
            PlayEvent::MobEffect(packet) if packet.entity_id == self.entity_id => {
                self.apply_effect(packet)
            }
            PlayEvent::RemoveMobEffect(packet) if packet.entity_id == self.entity_id => {
                self.remove_effect(packet)
            }
            PlayEvent::SetEntityData(packet) if packet.entity_id == self.entity_id => {
                self.apply_metadata(packet)
            }
            PlayEvent::GameEvent(event) if event.reason == GAME_EVENT_CHANGE_GAME_MODE => {
                self.game_mode = event.value as i8;
            }
            PlayEvent::Cooldown(cooldown) => self
                .cooldowns
                .set(&cooldown.cooldown_group, cooldown.cooldown_ticks),
            _ => return false,
        }
        true
    }

    fn apply_attributes(&mut self, packet: &UpdateAttributes) {
        for attribute in &packet.attributes {
            let Some(name) = self.dig_data.attributes.name(attribute.id) else {
                continue;
            };
            let instance = AttributeInstance {
                base: attribute.base,
                modifiers: attribute
                    .modifiers
                    .iter()
                    // The physics adds the sprint bonus itself from its own
                    // sprint state; the server's copy may lag behind it.
                    .filter(|m| m.id != SPRINTING_MODIFIER)
                    .map(|m| (m.id.clone(), (m.amount, m.operation)))
                    .collect(),
            };
            let exact = instance.value();
            let value = exact as f32;
            let attributes = &mut self.player.attributes;
            match name {
                "minecraft:movement_speed" => attributes.movement_speed = exact,
                "minecraft:gravity" => attributes.gravity = exact,
                "minecraft:jump_strength" => attributes.jump_strength = exact,
                "minecraft:step_height" => attributes.step_height = exact,
                "minecraft:sneaking_speed" => attributes.sneaking_speed = exact,
                "minecraft:water_movement_efficiency" => {
                    attributes.water_movement_efficiency = exact;
                }
                "minecraft:movement_efficiency" => attributes.movement_efficiency = exact,
                "minecraft:attack_damage" => attributes.attack_damage = exact,
                "minecraft:attack_speed" => attributes.attack_speed = exact,
                "minecraft:attack_knockback" => attributes.attack_knockback = exact,
                "minecraft:sweeping_damage_ratio" => attributes.sweeping_damage_ratio = exact,
                "minecraft:entity_interaction_range" => {
                    attributes.entity_interaction_range = exact;
                }
                "minecraft:block_interaction_range" => {
                    attributes.block_interaction_range = exact;
                }
                "minecraft:safe_fall_distance" => attributes.safe_fall_distance = exact,
                "minecraft:fall_damage_multiplier" => attributes.fall_damage_multiplier = exact,
                "minecraft:scale" => attributes.scale = exact,
                "minecraft:armor" => self.armor = value,
                "minecraft:max_health" => self.max_health = value,
                "minecraft:block_break_speed" => self.dig_state.block_break_speed = value,
                "minecraft:mining_efficiency" => self.dig_state.mining_efficiency = value,
                "minecraft:submerged_mining_speed" => {
                    self.dig_state.submerged_mining_speed = value;
                }
                _ => {}
            }
        }
    }

    fn apply_metadata(&mut self, packet: &SetEntityData) {
        for entry in &packet.entries {
            match (entry.index, &entry.value) {
                (METADATA_AIR_SUPPLY, EntityDataValue::Int(air)) => self.air = *air,
                (METADATA_FROZEN_TICKS, EntityDataValue::Int(ticks)) => self.frozen_ticks = *ticks,
                (METADATA_ADDITIONAL_HEARTS, EntityDataValue::Float(hearts)) => {
                    self.absorption = *hearts;
                }
                (METADATA_LIVING_FLAGS, EntityDataValue::Byte(flags)) => {
                    // The server ends a meal or drink by clearing the flag.
                    let active = (*flags as u8) & LIVING_FLAG_HAND_ACTIVE != 0;
                    let effects = self.active_use().effects;
                    self.item_user.server_flag(active, effects);
                    self.player.use_effects = effects;
                }
                _ => {}
            }
        }
    }

    fn effect_slot(&mut self, effect_id: i32) -> Option<&mut u8> {
        match self.dig_data.effects.name(effect_id)? {
            "minecraft:haste" => Some(&mut self.dig_effects.haste),
            "minecraft:conduit_power" => Some(&mut self.dig_effects.conduit_power),
            "minecraft:mining_fatigue" => Some(&mut self.dig_effects.mining_fatigue),
            // Speed and slowness need no slot: they reach movement as
            // `movement_speed` modifiers in Update Attributes.
            "minecraft:jump_boost" => Some(&mut self.player.effects.jump_boost),
            "minecraft:levitation" => Some(&mut self.player.effects.levitation),
            "minecraft:slow_falling" => Some(&mut self.player.effects.slow_falling),
            "minecraft:dolphins_grace" => Some(&mut self.player.effects.dolphins_grace),
            "minecraft:blindness" => Some(&mut self.player.effects.blindness),
            "minecraft:darkness" => Some(&mut self.player.effects.darkness),
            _ => None,
        }
    }

    fn apply_effect(&mut self, packet: &UpdateMobEffect) {
        let level = packet
            .amplifier
            .saturating_add(1)
            .clamp(0, i32::from(u8::MAX)) as u8;
        self.status.insert(
            packet.effect_id,
            ActiveEffect {
                amplifier: packet.amplifier,
                duration: packet.duration,
                ambient: packet.flags & EFFECT_FLAG_AMBIENT != 0,
                show_icon: packet.flags & EFFECT_FLAG_ICON != 0,
            },
        );
        if let Some(slot) = self.effect_slot(packet.effect_id) {
            *slot = level;
        }
    }

    fn remove_effect(&mut self, packet: &RemoveMobEffect) {
        self.drop_effect(packet.effect_id);
    }

    fn drop_effect(&mut self, effect_id: i32) {
        self.status.remove(&effect_id);
        if let Some(slot) = self.effect_slot(effect_id) {
            *slot = 0;
        }
    }

    fn expire_effects(&mut self) {
        let mut expired = Vec::new();
        for (id, effect) in &mut self.status {
            if effect.duration == EFFECT_INFINITE {
                continue;
            }
            effect.duration -= 1;
            if effect.duration <= 0 {
                expired.push(*id);
            }
        }
        for id in expired {
            self.drop_effect(id);
        }
    }

    /// The block being dug in survival and its break progress (0 to 1).
    pub fn dig_progress(&self) -> Option<(BlockPos, f32)> {
        self.interactor.dig_progress()
    }

    fn eye_in_water(&self, world: &impl CollisionWorld) -> bool {
        let [x, y, z] = self.player.position;
        let eye = y + f64::from(self.player.eye_height());
        let kind = world
            .block_physics(x.floor() as i32, eye.floor() as i32, z.floor() as i32)
            .kind;
        matches!(
            kind,
            BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
        )
    }

    /// Restarts the attack charge when the main-hand stack changed since the last tick, as
    /// vanilla does after its charge counter goes up. Clones only on a change.
    fn track_held_item(&mut self, world: &impl CollisionWorld) {
        let Some(view) = world.dig_world() else {
            return;
        };
        let current = player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))
            .and_then(|menu| view.world.inventory.player_slots.get(menu));
        let empty = Slot::empty();
        let current = current.unwrap_or(&empty);
        if *current != self.held {
            // Vanilla stops a use silently when the item itself changes; a
            // smaller stack (a bite) or new components keep it going.
            if current.item_id != self.held.item_id {
                self.item_user.stop();
            }
            self.held = current.clone();
            self.held_use = self.dig_data.held_use(current, &view.world.registries);
            self.interactor.reset_attack();
        }
        let offhand = view.world.inventory.offhand_item();
        if *offhand != self.offhand {
            if self.using_offhand && offhand.item_id != self.offhand.item_id {
                self.item_user.stop();
            }
            self.offhand = offhand.clone();
            self.offhand_use = self.dig_data.held_use(offhand, &view.world.registries);
        }
    }

    fn active_use(&self) -> HeldUse {
        if self.using_offhand {
            self.offhand_use
        } else {
            self.held_use
        }
    }

    /// The stack's cooldown group (its `use_cooldown` group, else the item id) is cooling down.
    fn cooling_down(&self, slot: &Slot, world: &impl CollisionWorld) -> bool {
        if slot.is_empty() {
            return false;
        }
        let named = slot.added.iter().find_map(|component| match component {
            DataComponent::UseCooldown(cooldown) => cooldown.cooldown_group.as_deref(),
            _ => None,
        });
        if let Some(group) = named {
            return self.cooldowns.is_cooling(group);
        }
        let Some(view) = world.dig_world() else {
            return false;
        };
        self.dig_data
            .item_name(slot.item_id, &view.world.registries)
            .is_some_and(|group| self.cooldowns.is_cooling(group))
    }

    fn held_tool<'a>(&'a self, view: &WorldCollider<'a>) -> Option<&'a Tool> {
        let menu = player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))?;
        let held = view.world.inventory.player_slots.get(menu)?;
        if held.is_empty() {
            return None;
        }
        self.dig_data.tool(held.item_id, &view.world.registries)
    }

    fn dig_speed(&self, world: &impl CollisionWorld, hit: Option<&BlockHit>) -> f32 {
        let Some(hit) = hit else {
            return 0.0;
        };
        let effects = self.dig_effects;
        let state = DigState {
            haste: effects.haste.max(effects.conduit_power),
            mining_fatigue: effects.mining_fatigue,
            eye_in_water: self.eye_in_water(world),
            on_ground: self.player.on_ground,
            ..self.dig_state
        };
        let unknown = DigBlock {
            name: "",
            protocol_id: None,
            hardness: dig::UNKNOWN,
        };
        let Some(view) = world.dig_world() else {
            return dig::destroy_progress(None, &unknown, None, &state);
        };
        let [x, y, z] = hit.pos;
        let block = view
            .world
            .block(x, y, z)
            .and_then(|block| view.dig_block(block))
            .unwrap_or(unknown);
        let tool = self.held_tool(&view);
        dig::destroy_progress(tool, &block, Some(&view.world.registries), &state)
    }

    pub fn crosshair_hit(&self, world: &impl CollisionWorld) -> Option<BlockHit> {
        if !self.positioned {
            return None;
        }
        let eye = [
            self.player.position[0],
            self.player.position[1] + f64::from(self.player.eye_height()),
            self.player.position[2],
        ];
        let direction = view_vector(self.player.yaw, self.player.pitch);
        raycast_block(
            world,
            eye,
            direction,
            self.player.attributes.block_interaction_range,
        )
    }

    fn interact(&mut self, packets: Vec<InteractionPacket>, out: &mut Vec<Outgoing>) {
        out.extend(packets.into_iter().map(Outgoing::Interact));
    }

    /// A click of the attack key. `targets` are the entities the crosshair may pick.
    pub fn press_attack(
        &mut self,
        world: &impl CollisionWorld,
        targets: impl IntoIterator<Item = PickTarget>,
        out: &mut Vec<Outgoing>,
    ) {
        // Attack clicks are swallowed while an item is in use, like vanilla.
        if self.dead || self.item_user.is_using() {
            return;
        }
        self.attack_held = true;
        if !self.positioned {
            return;
        }
        let hit = self.crosshair_hit(world);
        let entity = self.crosshair_entity(hit.as_ref(), targets);
        let speed = if entity.is_some() {
            0.0
        } else {
            self.dig_speed(world, hit.as_ref())
        };
        let strength = self.interactor.attack_strength(0.5);
        let packets = self.interactor.press_attack(
            entity,
            hit.as_ref(),
            self.player.crouching,
            self.player.abilities.instabuild,
            speed,
        );
        if entity.is_some()
            && attack_knocks_back(
                self.player.attributes.attack_knockback,
                self.player.sprinting,
                strength,
            )
        {
            self.player.slow_after_hit();
        }
        self.interact(packets, out);
    }

    /// The attack charge the attack indicator shows.
    pub fn attack_strength(&self) -> f32 {
        self.interactor.attack_strength(0.0)
    }

    /// The fully charged indicator: the charge is full, it takes more than 5 ticks, and the
    /// crosshair is on an entity that `is_living` accepts.
    pub fn attack_ready(
        &self,
        world: &impl CollisionWorld,
        targets: impl IntoIterator<Item = PickTarget>,
        is_living: impl Fn(i32) -> bool,
    ) -> bool {
        if !self.positioned
            || self.attack_strength() < 1.0
            || self.interactor.attack_period() <= ATTACK_READY_MIN_PERIOD
        {
            return false;
        }
        let hit = self.crosshair_hit(world);
        self.crosshair_entity(hit.as_ref(), targets)
            .is_some_and(|entity| is_living(entity.id))
    }

    fn eye_array(&self) -> [f64; 3] {
        [
            self.player.position[0],
            self.player.position[1] + f64::from(self.player.eye_height()),
            self.player.position[2],
        ]
    }

    /// The entity under the crosshair: nearer than the block under it and within the
    /// entity interaction range. The own player is never a target.
    fn crosshair_entity(
        &self,
        block: Option<&BlockHit>,
        targets: impl IntoIterator<Item = PickTarget>,
    ) -> Option<EntityHit> {
        let eye = self.eye_array();
        let block_distance = block.map(|hit| {
            let dx = hit.hit[0] - eye[0];
            let dy = hit.hit[1] - eye[1];
            let dz = hit.hit[2] - eye[2];
            (dx * dx + dy * dy + dz * dz).sqrt()
        });
        let own = self.entity_id;
        pick_entity(
            eye,
            view_vector(self.player.yaw, self.player.pitch),
            self.player.attributes.entity_interaction_range,
            block_distance,
            targets.into_iter().filter(|target| target.id != own),
        )
    }

    pub fn release_attack(&mut self, out: &mut Vec<Outgoing>) {
        if self.dead {
            return;
        }
        self.attack_held = false;
        let packets = self.interactor.release_attack();
        self.interact(packets, out);
    }

    /// A press of the use key. The click is handled now; holding the key
    /// retries every 4 ticks and releasing it ends a use ([`Self::release_use`]).
    pub fn press_use(&mut self, world: &impl CollisionWorld, out: &mut Vec<Outgoing>) {
        if self.dead {
            return;
        }
        self.use_down = true;
        if self.positioned && self.item_user.click() == UseKey::Use {
            self.use_item(world, out);
        }
    }

    pub fn release_use(&mut self) {
        self.use_down = false;
    }

    /// One use attempt (vanilla `startUseItem`): Use Item On for a block
    /// under the crosshair, then Use Item when the block did nothing and the
    /// held item has a use of its own; the item is then held if it can start.
    /// When the main hand starts nothing the off hand gets its own Use Item
    /// (a shield in the off hand with a sword in the main hand).
    fn use_item(&mut self, world: &impl CollisionWorld, out: &mut Vec<Outgoing>) {
        let hit = self.crosshair_hit(world);
        let (yaw, pitch) = (self.player.yaw, self.player.pitch);
        if let Some(target) = self.entity_to_use(world, hit.as_ref()) {
            self.use_on_entity(world, target, out);
            return;
        }
        // An empty hand sends no Use Item (`boat`: a miss with empty hands sends nothing).
        let main_empty = self.held.is_empty();
        let mut packets = if hit.is_none() && main_empty {
            Vec::new()
        } else {
            self.interactor.press_use(hit.as_ref(), yaw, pitch)
        };
        let action = self.held_use.action;
        let offhand_action = self.offhand_use.action;
        if let Some(hit) = &hit {
            let block_acts = !self.player.crouching && self.block_has_action(world, hit);
            if block_acts || (action == UseAction::None && offhand_action == UseAction::None) {
                self.interact(packets, out);
                return;
            }
            if !main_empty {
                packets.extend(self.interactor.press_use(None, yaw, pitch));
            }
        }
        self.interact(packets, out);
        let context = UseContext {
            food_level: self.player.food_level,
            instabuild: self.player.abilities.instabuild || self.player.abilities.invulnerable,
            has_ammo: self.has_arrows(world),
        };
        if action.starts(context) && !self.cooling_down(&self.held, world) {
            self.start_use(false);
            return;
        }
        if self.offhand.is_empty() {
            return;
        }
        let mut packets = Vec::new();
        if let Some(hit) = &hit {
            packets.push(self.interactor.use_item_on_in(OFF_HAND, hit));
        }
        packets.push(self.interactor.use_item_in(OFF_HAND, yaw, pitch));
        self.interact(packets, out);
        if offhand_action.starts(context) && !self.cooling_down(&self.offhand, world) {
            self.start_use(true);
        }
    }

    /// The entity under the crosshair for a right click: its id, the hit point relative to its
    /// feet and what the click does to it on the client.
    fn entity_to_use(
        &self,
        world: &impl CollisionWorld,
        block: Option<&BlockHit>,
    ) -> Option<(i32, [f32; 3], EntityUse)> {
        let view = world.dig_world()?;
        let hit = self.crosshair_entity(block, pick_targets(view.world))?;
        let entity = view.world.entities.get(hit.id)?;
        let name = view.world.registries.entity_type_name(entity.kind)?;
        let size = mako_world_v774::sizes::entity_size(name)?;
        let [x, y, z] = entity.position;
        let bounds = Aabb::from_feet(x, y, z, size.width, size.height);
        let eye = self.eye_array();
        let length = match block {
            Some(block) => {
                let d = [
                    block.hit[0] - eye[0],
                    block.hit[1] - eye[1],
                    block.hit[2] - eye[2],
                ];
                (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
            }
            None => self
                .player
                .attributes
                .block_interaction_range
                .max(self.player.attributes.entity_interaction_range),
        };
        let look = view_vector(self.player.yaw, self.player.pitch);
        let point = entity_hit_point(eye, look, length, &bounds);
        let location = [
            (point[0] - x) as f32,
            (point[1] - y) as f32,
            (point[2] - z) as f32,
        ];
        Some((hit.id, location, EntityUse::of(name)))
    }

    /// Vanilla `startUseItem` on an entity: each hand in turn interacts with it, then uses
    /// its item, until one of them is consumed or starts a use.
    fn use_on_entity(
        &mut self,
        world: &impl CollisionWorld,
        (target, location, kind): (i32, [f32; 3], EntityUse),
        out: &mut Vec<Outgoing>,
    ) {
        let (yaw, pitch) = (self.player.yaw, self.player.pitch);
        let context = UseContext {
            food_level: self.player.food_level,
            instabuild: self.player.abilities.instabuild || self.player.abilities.invulnerable,
            has_ammo: self.has_arrows(world),
        };
        for (hand, offhand) in [(MAIN_HAND, false), (OFF_HAND, true)] {
            let (packets, consumed) =
                self.interactor
                    .use_on_entity(hand, target, location, self.player.crouching, kind);
            self.interact(packets, out);
            if consumed {
                return;
            }
            let (stack, held) = if offhand {
                (&self.offhand, self.offhand_use)
            } else {
                (&self.held, self.held_use)
            };
            if stack.is_empty() {
                continue;
            }
            let starts = held.action.starts(context) && !self.cooling_down(stack, world);
            let packet = self.interactor.use_item_in(hand, yaw, pitch);
            self.interact(vec![packet], out);
            if starts {
                self.start_use(offhand);
                return;
            }
        }
    }

    fn start_use(&mut self, offhand: bool) {
        self.using_offhand = offhand;
        let held = self.active_use();
        self.item_user
            .start_blocking(held.effects, held.block_delay);
        self.player.use_effects = held.effects;
    }

    fn block_has_action(&self, world: &impl CollisionWorld, hit: &BlockHit) -> bool {
        let Some(view) = world.dig_world() else {
            return false;
        };
        let [x, y, z] = hit.pos;
        view.world
            .block(x, y, z)
            .and_then(|block| view.dig_block(block))
            .is_some_and(|block| v774_item_use::block_has_action(block.name))
    }

    fn has_arrows(&self, world: &impl CollisionWorld) -> bool {
        let Some(view) = world.dig_world() else {
            return false;
        };
        view.world.inventory.player_slots.iter().any(|slot| {
            !slot.is_empty()
                && self
                    .dig_data
                    .item_name(slot.item_id, &view.world.registries)
                    .is_some_and(v774_item_use::is_arrow)
        })
    }

    pub fn select_slot(&mut self, slot: i16, out: &mut Vec<Outgoing>) {
        if self.dead {
            return;
        }
        if let Some(packet) = self.interactor.select_slot(slot) {
            out.push(Outgoing::Interact(packet));
        }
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
        self.eyes_in_water = self.eye_in_water(world);
        // While dead the keyboard belongs to the death screen: movement input
        // reads as zero and the body stays where it died. The physics tick
        // and its packets keep their usual cadence; the server ignores them.
        let input = if self.dead { Input::default() } else { input };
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
        // The use key before the player moves, like vanilla `handleKeybinds`.
        match self.item_user.key(self.use_down && !self.dead, false) {
            UseKey::Nothing => {}
            UseKey::Use => self.use_item(world, out),
            UseKey::Release(packet) => {
                out.push(Outgoing::Interact(InteractionPacket::Action(packet)));
            }
        }
        let input = Input {
            using_item: self.item_user.is_using(),
            ..input
        };
        self.expire_effects();
        self.previous = self.player.position;
        self.update_flight(input, out);
        let tick = self.player.tick_pushed(input, world, &self.pushers);
        self.item_user.tick();
        self.cooldowns.tick();
        self.interactor.tick_attack();
        self.track_held_item(world);
        self.interactor
            .set_attack_speed(self.player.attributes.attack_speed);
        if let Some(packet) = tick.input_packet {
            out.push(Outgoing::Input(packet));
        }
        // Vanilla reports a sprint change with a Player Command right before
        // the movement packet of the same tick.
        if self.player.sprinting != self.sent_sprinting {
            self.sent_sprinting = self.player.sprinting;
            out.push(Outgoing::PlayerCommand(PlayerCommand {
                entity_id: self.entity_id,
                action: if self.player.sprinting {
                    COMMAND_START_SPRINTING
                } else {
                    COMMAND_STOP_SPRINTING
                },
                jump_boost: 0,
            }));
        }
        if let Some(packet) = tick.move_packet {
            out.push(Outgoing::Move(packet));
        }
        out.push(Outgoing::TickEnd(tick.client_tick_end));
        if self.attack_held {
            let hit = self.crosshair_hit(world);
            let speed = self.dig_speed(world, hit.as_ref());
            let packets = self.interactor.continue_attack(
                hit.as_ref(),
                self.player.abilities.instabuild,
                speed,
            );
            self.interact(packets, out);
        }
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

/// Entities the crosshair may target, with their boxes from the size table. Lazy: nothing is
/// collected, and it only runs on a click.
pub(crate) fn pick_targets(
    world: &mako_world_v774::World,
) -> impl Iterator<Item = PickTarget> + '_ {
    world.entities.iter().filter_map(|entity| {
        let name = world.registries.entity_type_name(entity.kind)?;
        let size = mako_world_v774::sizes::entity_size(name).filter(|size| size.pickable)?;
        let [x, y, z] = entity.position;
        Some(PickTarget {
            id: entity.id,
            bounds: Aabb::from_feet(x, y, z, size.width, size.height),
        })
    })
}

#[cfg(test)]
mod tests {
    use mako_physics_v774::{Aabb, BlockPhysics, Direction};
    use mako_protocol::v774::play::BlockPos;

    fn team(name: &str, rule: i32) -> Team {
        Team {
            name: name.to_string(),
            display_name: mako_protocol::v774::nbt::Nbt::String(String::new()),
            flags: 0,
            name_tag_visibility: 0,
            collision_rule: rule,
            color: 0,
            prefix: mako_protocol::v774::nbt::Nbt::String(String::new()),
            suffix: mako_protocol::v774::nbt::Nbt::String(String::new()),
            members: Vec::new(),
        }
    }

    #[test]
    fn team_collision_rules_decide_who_pushes() {
        let always = team("a", 0);
        let never = team("n", COLLISION_NEVER);
        let others = team("o", PUSH_OTHER_TEAMS);
        let own = team("w", PUSH_OWN_TEAM);
        assert!(teams_collide(None, None));
        assert!(teams_collide(Some(&always), None));
        assert!(!teams_collide(Some(&never), None));
        assert!(!teams_collide(None, Some(&never)));
        assert!(!teams_collide(Some(&others), Some(&others)));
        assert!(teams_collide(Some(&others), Some(&always)));
        assert!(teams_collide(Some(&own), Some(&own)));
        assert!(!teams_collide(Some(&own), None));
        assert!(!teams_collide(Some(&always), Some(&own)));
    }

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
        local.join(5, 0, false);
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

    fn looking_down() -> LocalPlayer {
        let (mut local, _) = joined();
        local.apply_rotation(&PlayerRotation {
            yaw: 0.0,
            relative_yaw: false,
            pitch: 90.0,
            relative_pitch: false,
        });
        local
    }

    fn interactions(out: &[Outgoing]) -> Vec<&InteractionPacket> {
        out.iter()
            .filter_map(|packet| match packet {
                Outgoing::Interact(interaction) => Some(interaction),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_crosshair_targets_the_block_in_the_look_direction() {
        let mut unpositioned = LocalPlayer::new();
        unpositioned.join(5, 0, false);
        assert!(unpositioned.crosshair_hit(&world()).is_none());
        let local = looking_down();
        let hit = local.crosshair_hit(&world()).unwrap();
        assert_eq!(hit.pos, [0, 63, 0]);
        assert_eq!(hit.face, Direction::Up);
        assert_eq!(hit.cursor(), [0.5, 1.0, 0.5]);
    }

    #[test]
    fn creative_attacks_insta_break_in_vanilla_order() {
        let mut local = looking_down();
        local.apply_abilities(ABILITY_INSTABUILD, 0.05, 0.1);
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        let packets = interactions(&out);
        assert_eq!(packets.len(), 3);
        assert!(matches!(packets[0], InteractionPacket::Swing(_)));
        let InteractionPacket::Action(start) = packets[1] else {
            panic!("expected a start action");
        };
        assert_eq!(start.status, 0);
        assert_eq!(start.location, BlockPos { x: 0, y: 63, z: 0 });
        assert_eq!(start.face, 1);
        let InteractionPacket::Action(stop) = packets[2] else {
            panic!("expected a stop action");
        };
        assert_eq!(stop.status, 2);
        assert_eq!(stop.location, start.location);
        assert_eq!(stop.sequence, start.sequence + 1);
    }

    #[test]
    fn survival_digs_while_held_and_cancels_on_release() {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        let packets = interactions(&out);
        assert_eq!(packets.len(), 2);
        assert!(matches!(packets[0], InteractionPacket::Swing(_)));
        assert!(matches!(packets[1], InteractionPacket::Action(_)));
        out.clear();
        local.advance(0.05, Input::default(), &world(), &mut out);
        let packets = interactions(&out);
        assert!(matches!(packets[..], [InteractionPacket::Swing(_)]));
        out.clear();
        local.release_attack(&mut out);
        let packets = interactions(&out);
        let [InteractionPacket::Action(cancel)] = packets[..] else {
            panic!("expected exactly one cancel action");
        };
        assert_eq!(cancel.status, 1);
        assert_eq!(cancel.location, BlockPos { x: 0, y: 63, z: 0 });
    }

    fn ticks_for(per_tick: f32) -> u32 {
        let mut total = 0.0f32;
        let mut ticks = 0;
        while total < 1.0 {
            total += per_tick;
            ticks += 1;
        }
        ticks
    }

    fn settled() -> LocalPlayer {
        let mut local = looking_down();
        for _ in 0..2 {
            local.tick(Input::default(), &world(), &mut Vec::new());
        }
        assert!(local.player().on_ground);
        local
    }

    fn dig_until_stop(local: &mut LocalPlayer) -> u32 {
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        for tick in 1..1000 {
            out.clear();
            local.tick(Input::default(), &world(), &mut out);
            let stopped = interactions(&out).iter().any(
                |packet| matches!(packet, InteractionPacket::Action(action) if action.status == 2),
            );
            if stopped {
                return tick;
            }
        }
        panic!("the block never broke");
    }

    #[test]
    fn survival_digging_finishes_with_stop_and_reports_progress() {
        let mut local = settled();
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        assert_eq!(
            local.dig_progress(),
            Some((BlockPos { x: 0, y: 63, z: 0 }, 0.0))
        );
        for _ in 0..10 {
            local.tick(Input::default(), &world(), &mut out);
        }
        let (pos, progress) = local.dig_progress().unwrap();
        assert_eq!(pos, BlockPos { x: 0, y: 63, z: 0 });
        assert!((progress - 10.0 / 60.0).abs() < 1e-4, "{progress}");

        let mut local = settled();
        assert_eq!(dig_until_stop(&mut local), ticks_for(1.0 / 2.0 / 30.0));
        assert_eq!(local.dig_progress(), None);
    }

    fn dig_data() -> Arc<DigData> {
        let items = ItemRegistry::from_items_report(
            br##"{
                "minecraft:air": {},
                "minecraft:wooden_pickaxe": {"components": {"minecraft:tool": {"rules": [
                    {"blocks": "#minecraft:mineable/pickaxe", "correct_for_drops": true, "speed": 2.0}
                ]}}}
            }"##,
        )
        .unwrap();
        let attributes = ReportNames::from_names([
            "minecraft:block_break_speed",
            "minecraft:armor",
            "minecraft:max_health",
            "minecraft:movement_speed",
            "minecraft:attack_speed",
        ]);
        let effects = ReportNames::from_names([
            "minecraft:speed",
            "minecraft:haste",
            "minecraft:mining_fatigue",
            "minecraft:poison",
            "minecraft:wither",
            "minecraft:hunger",
            "minecraft:levitation",
        ]);
        Arc::new(DigData::new(&items, attributes, effects))
    }

    #[test]
    fn held_items_resolve_their_tool_by_network_id() {
        let data = dig_data();
        let lookups = RegistryLookups::empty();
        assert!(data.tool(0, &lookups).is_none());
        let tool = data.tool(1, &lookups).unwrap();
        assert_eq!(tool.rules[0].speed, Some(2.0));
        assert!(data.tool(2, &lookups).is_none());
        assert!(data.tool(-1, &lookups).is_none());
    }

    #[test]
    fn own_haste_and_break_speed_attribute_change_the_dig_time() {
        use mako_protocol::v774::entities::clientbound::{AttributeModifier, EntityAttribute};
        let mut local = settled();
        local.dig_data = dig_data();
        let mut out = Vec::new();
        let haste = UpdateMobEffect {
            entity_id: 5,
            effect_id: 1,
            amplifier: 4,
            duration: 600,
            flags: 0,
        };
        assert!(local.apply_event(&PlayEvent::MobEffect(haste), &mut out));
        assert_eq!(dig_until_stop(&mut local), ticks_for(2.0 / 2.0 / 30.0));
        assert!(local.apply_event(
            &PlayEvent::RemoveMobEffect(RemoveMobEffect {
                entity_id: 5,
                effect_id: 1,
            }),
            &mut out
        ));
        let other = UpdateMobEffect {
            entity_id: 6,
            ..haste
        };
        assert!(!local.apply_event(&PlayEvent::MobEffect(other), &mut out));

        let mut local = settled();
        local.dig_data = dig_data();
        let slow = UpdateAttributes {
            entity_id: 5,
            attributes: vec![EntityAttribute {
                id: 0,
                base: 1.0,
                modifiers: vec![AttributeModifier {
                    id: "test:half".into(),
                    amount: -0.5,
                    operation: 1,
                }],
            }],
        };
        assert!(local.apply_event(&PlayEvent::Attributes(slow), &mut out));
        assert_eq!(dig_until_stop(&mut local), ticks_for(0.5 / 2.0 / 30.0));
    }

    fn effect_packet(effect_id: i32, duration: i32, flags: u8) -> UpdateMobEffect {
        UpdateMobEffect {
            entity_id: 5,
            effect_id,
            amplifier: 1,
            duration,
            flags,
        }
    }

    fn hud_state() -> LocalPlayer {
        let mut local = settled();
        local.dig_data = dig_data();
        local
    }

    #[test]
    fn movement_attributes_and_effects_reach_the_physics() {
        use mako_protocol::v774::entities::clientbound::{AttributeModifier, EntityAttribute};
        let mut local = hud_state();
        let mut out = Vec::new();
        let modifier = |id: &str, amount: f64, operation| AttributeModifier {
            id: id.into(),
            amount,
            operation,
        };
        let packet = UpdateAttributes {
            entity_id: 5,
            attributes: vec![
                EntityAttribute {
                    id: 3,
                    base: f64::from(0.1f32),
                    modifiers: vec![
                        modifier("minecraft:effect.speed", f64::from(0.4f32), 2),
                        // The physics applies sprinting itself.
                        modifier("minecraft:sprinting", f64::from(0.3f32), 2),
                    ],
                },
                EntityAttribute {
                    id: 4,
                    base: 4.0,
                    modifiers: vec![modifier("minecraft:base_attack_speed", -2.4, 0)],
                },
            ],
        };
        assert!(local.apply_event(&PlayEvent::Attributes(packet), &mut out));
        let attributes = local.player().attributes;
        assert_eq!(
            attributes.movement_speed,
            f64::from(0.1f32) * (1.0 + f64::from(0.4f32))
        );
        assert_eq!(attributes.attack_speed, 4.0 - 2.4);

        let levitation = UpdateMobEffect {
            effect_id: 6,
            amplifier: 2,
            ..effect_packet(6, 200, 0)
        };
        assert!(local.apply_event(&PlayEvent::MobEffect(levitation), &mut out));
        assert_eq!(local.player().effects.levitation, 3);
        let removed = RemoveMobEffect {
            entity_id: 5,
            effect_id: 6,
        };
        assert!(local.apply_event(&PlayEvent::RemoveMobEffect(removed), &mut out));
        assert_eq!(local.player().effects.levitation, 0);
    }

    #[test]
    fn armor_and_max_health_come_from_the_attributes_packet() {
        use mako_protocol::v774::entities::clientbound::EntityAttribute;
        let mut local = hud_state();
        assert_eq!(local.armor_points(), 0);
        assert_eq!(local.max_health(), 20.0);
        let mut out = Vec::new();
        let packet = UpdateAttributes {
            entity_id: 5,
            attributes: vec![
                EntityAttribute {
                    id: 1,
                    base: 11.6,
                    modifiers: Vec::new(),
                },
                EntityAttribute {
                    id: 2,
                    base: 30.0,
                    modifiers: Vec::new(),
                },
            ],
        };
        assert!(local.apply_event(&PlayEvent::Attributes(packet.clone()), &mut out));
        assert_eq!(local.armor_points(), 11);
        assert_eq!(local.max_health(), 30.0);
        let other = UpdateAttributes {
            entity_id: 9,
            ..packet
        };
        assert!(!local.apply_event(&PlayEvent::Attributes(other), &mut out));
    }

    #[test]
    fn air_frozen_ticks_and_absorption_come_from_entity_data() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        let mut local = hud_state();
        assert_eq!(local.air_supply(), MAX_AIR_SUPPLY);
        assert_eq!(local.absorption_points(), 0);
        let entry = |index, value| EntityDataEntry { index, value };
        let mut out = Vec::new();
        let packet = SetEntityData {
            entity_id: 5,
            entries: vec![
                entry(1, EntityDataValue::Int(140)),
                entry(7, EntityDataValue::Int(90)),
                entry(METADATA_ADDITIONAL_HEARTS, EntityDataValue::Float(3.5)),
                entry(2, EntityDataValue::Int(77)),
            ],
        };
        assert!(local.apply_event(&PlayEvent::SetEntityData(packet), &mut out));
        assert_eq!(local.air_supply(), 140);
        assert_eq!(local.frozen_ticks(), 90);
        assert_eq!(local.absorption_points(), 4);
        let foreign = SetEntityData {
            entity_id: 6,
            entries: vec![entry(1, EntityDataValue::Int(5))],
        };
        assert!(!local.apply_event(&PlayEvent::SetEntityData(foreign), &mut out));
        assert_eq!(local.air_supply(), 140);
    }

    #[test]
    fn status_effects_follow_update_and_remove_packets() {
        let mut local = hud_state();
        let mut out = Vec::new();
        assert!(local.status_effects().next().is_none());
        assert!(local.apply_event(&PlayEvent::MobEffect(effect_packet(3, 600, 0x05)), &mut out));
        assert!(local.apply_event(&PlayEvent::MobEffect(effect_packet(0, -1, 0x02)), &mut out));
        let effects: Vec<_> = local.status_effects().collect();
        assert_eq!(effects.len(), 2);
        assert_eq!(effects[0].0, "minecraft:speed");
        assert!(!effects[0].1.show_icon && !effects[0].1.ambient);
        assert_eq!(effects[1].0, "minecraft:poison");
        assert_eq!(effects[1].1.duration, 600);
        assert!(effects[1].1.ambient && effects[1].1.show_icon);
        assert!(local.has_effect("minecraft:poison"));
        assert!(local.apply_event(&PlayEvent::MobEffect(effect_packet(3, 40, 0x04)), &mut out));
        assert_eq!(local.status_effects().nth(1).unwrap().1.duration, 40);
        let remove = RemoveMobEffect {
            entity_id: 5,
            effect_id: 3,
        };
        assert!(local.apply_event(&PlayEvent::RemoveMobEffect(remove), &mut out));
        assert!(!local.has_effect("minecraft:poison"));
        assert_eq!(local.status_effects().count(), 1);
    }

    #[test]
    fn effects_count_down_and_expire_but_infinite_ones_stay() {
        let mut local = hud_state();
        let mut out = Vec::new();
        local.apply_event(&PlayEvent::MobEffect(effect_packet(1, 3, 0x04)), &mut out);
        local.apply_event(&PlayEvent::MobEffect(effect_packet(4, -1, 0x04)), &mut out);
        for left in [2, 1] {
            local.tick(Input::default(), &world(), &mut Vec::new());
            assert_eq!(local.status_effects().next().unwrap().1.duration, left);
        }
        assert_eq!(local.dig_effects.haste, 2);
        local.tick(Input::default(), &world(), &mut Vec::new());
        assert!(!local.has_effect("minecraft:haste"));
        assert_eq!(local.dig_effects.haste, 0);
        for _ in 0..100 {
            local.tick(Input::default(), &world(), &mut Vec::new());
        }
        assert!(local.has_effect("minecraft:wither"));
    }

    #[test]
    fn the_hud_input_reads_effects_air_absorption_and_armor() {
        use crate::v774_hud::HudInput;
        use mako_protocol::v774::metadata::EntityDataEntry;
        let mut local = hud_state();
        let mut out = Vec::new();
        local.apply_event(&PlayEvent::MobEffect(effect_packet(3, 300, 0x04)), &mut out);
        local.apply_event(&PlayEvent::MobEffect(effect_packet(5, 300, 0x00)), &mut out);
        local.apply_event(&PlayEvent::MobEffect(effect_packet(0, 90, 0x05)), &mut out);
        let data = SetEntityData {
            entity_id: 5,
            entries: vec![
                EntityDataEntry {
                    index: 7,
                    value: EntityDataValue::Int(140),
                },
                EntityDataEntry {
                    index: METADATA_ADDITIONAL_HEARTS,
                    value: EntityDataValue::Float(2.0),
                },
            ],
        };
        local.apply_event(&PlayEvent::SetEntityData(data), &mut out);
        let input = HudInput::from_player(&local, true, false);
        assert!(input.poisoned && input.hunger && input.frozen);
        assert!(!input.withered);
        assert_eq!(input.absorption, 2);
        assert_eq!(input.air, MAX_AIR_SUPPLY);
        let icons: Vec<_> = input
            .effects
            .iter()
            .map(|e| (e.harmful, e.ambient, e.duration))
            .collect();
        assert_eq!(icons, [(false, true, 90), (true, false, 300)]);
    }

    #[test]
    fn using_targets_the_block_under_the_crosshair() {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press_use(&world(), &mut out);
        let packets = interactions(&out);
        let [InteractionPacket::UseItemOn(use_on)] = packets[..] else {
            panic!("expected exactly one use-on packet");
        };
        assert_eq!(use_on.location, BlockPos { x: 0, y: 63, z: 0 });
        assert_eq!(use_on.direction, 1);
        assert_eq!(use_on.cursor, [0.5, 1.0, 0.5]);
    }

    #[test]
    fn using_without_a_target_sends_use_item() {
        let (mut local, _) = joined();
        local.apply_rotation(&PlayerRotation {
            yaw: 0.0,
            relative_yaw: false,
            pitch: -90.0,
            relative_pitch: false,
        });
        let mut out = Vec::new();
        local.press_use(&world(), &mut out);
        assert!(interactions(&out).is_empty(), "empty hands send nothing");
        local.release_use();
        local.held = Slot {
            count: 1,
            item_id: 1,
            added: Vec::new(),
            removed: Vec::new(),
        };
        let mut out = Vec::new();
        local.press_use(&world(), &mut out);
        let packets = interactions(&out);
        let [InteractionPacket::UseItem(use_item)] = packets[..] else {
            panic!("expected exactly one use-item packet");
        };
        assert_eq!(use_item.pitch, -90.0);
    }

    #[test]
    fn hotbar_slots_are_selected_once_and_the_server_can_override() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.select_slot(3, &mut out);
        local.select_slot(3, &mut out);
        let packets = interactions(&out);
        let [InteractionPacket::HeldSlot(held)] = packets[..] else {
            panic!("expected exactly one held-slot packet");
        };
        assert_eq!(held.slot, 3);
        assert_eq!(local.selected_slot(), 3);
        local.apply_held_slot(5);
        assert_eq!(local.selected_slot(), 5);
        local.select_slot(5, &mut out);
        assert_eq!(interactions(&out).len(), 1);
    }

    #[test]
    fn set_health_tracks_vitals_and_the_sprint_food_level() {
        let (mut local, _) = joined();
        assert_eq!(local.vitals(), VitalSigns::default());
        local.apply_health(&SetHealth {
            health: 14.5,
            food: 17,
            saturation: 2.5,
        });
        assert_eq!(
            local.vitals(),
            VitalSigns {
                health: 14.5,
                food: 17,
                saturation: 2.5,
            }
        );
        assert_eq!(local.player().food_level, 17);
        local.apply_health(&SetHealth {
            health: 20.0,
            food: 20,
            saturation: 5.0,
        });
        assert_eq!(local.vitals().health, 20.0);
    }

    #[test]
    fn applying_experience_clamps_progress_and_level() {
        let (mut local, _) = joined();
        local.apply_experience(&SetExperience {
            progress: 0.4,
            level: 12,
            total: 200,
        });
        assert_eq!(local.xp_progress(), 0.4);
        assert_eq!(local.xp_level(), 12);
        local.apply_experience(&SetExperience {
            progress: 1.7,
            level: -2,
            total: 0,
        });
        assert_eq!(local.xp_progress(), 1.0);
        assert_eq!(local.xp_level(), 0);
    }

    #[test]
    fn joining_stores_the_game_mode_and_hardcore_flag_and_resets_vitals() {
        let mut local = LocalPlayer::new();
        local.join(5, 1, true);
        assert_eq!(local.game_mode(), 1);
        assert!(local.hardcore());
        local.apply_health(&SetHealth {
            health: 12.0,
            food: 9,
            saturation: 1.0,
        });
        local.join(6, 0, false);
        assert_eq!(local.entity_id(), 6);
        assert_eq!(local.game_mode(), 0);
        assert!(!local.hardcore());
        assert_eq!(local.vitals(), VitalSigns::default());
        assert!(!local.is_positioned());
    }

    #[test]
    fn a_game_mode_change_event_switches_the_game_mode() {
        let mut local = LocalPlayer::new();
        local.join(5, 1, false);
        let event = mako_protocol::v774::play::clientbound::GameEvent {
            reason: GAME_EVENT_CHANGE_GAME_MODE,
            value: 0.0,
        };
        assert!(local.apply_event(&PlayEvent::GameEvent(event), &mut Vec::new()));
        assert_eq!(local.game_mode(), 0);
        let rain = mako_protocol::v774::play::clientbound::GameEvent {
            reason: 1,
            value: 0.0,
        };
        assert!(!local.apply_event(&PlayEvent::GameEvent(rain), &mut Vec::new()));
    }

    #[test]
    fn play_events_drive_the_tracked_vitals_and_selection() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        assert!(local.apply_event(
            &PlayEvent::Health(SetHealth {
                health: 14.5,
                food: 17,
                saturation: 2.5,
            }),
            &mut out,
        ));
        assert_eq!(
            local.vitals(),
            VitalSigns {
                health: 14.5,
                food: 17,
                saturation: 2.5,
            }
        );
        assert_eq!(local.player().food_level, 17);
        assert!(local.apply_event(
            &PlayEvent::Health(SetHealth {
                health: 20.0,
                food: 20,
                saturation: 5.0,
            }),
            &mut out,
        ));
        assert_eq!(local.vitals().health, 20.0);
        assert!(local.apply_event(&PlayEvent::HeldSlot(4), &mut out));
        assert_eq!(local.selected_slot(), 4);
        assert!(!local.apply_event(&PlayEvent::ViewDistance(12), &mut out));
    }

    fn dead(local: &mut LocalPlayer) {
        local.apply_health(&SetHealth {
            health: 0.0,
            food: 20,
            saturation: 5.0,
        });
    }

    #[test]
    fn death_interrupts_digging_without_a_cancel_packet() {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        assert_eq!(interactions(&out).len(), 2);
        out.clear();
        assert!(!local.is_dead());
        dead(&mut local);
        assert!(local.is_dead());
        assert!(
            interactions(&out).is_empty(),
            "death drops the dig silently"
        );
        local.release_attack(&mut out);
        assert!(interactions(&out).is_empty());
    }

    #[test]
    fn death_freezes_interaction_and_movement_input() {
        let mut local = looking_down();
        dead(&mut local);
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        local.press_use(&world(), &mut out);
        local.select_slot(3, &mut out);
        assert!(out.is_empty());
        let start = local.player().position;
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        for _ in 0..10 {
            local.advance(0.05, forward, &world(), &mut out);
        }
        for packet in &out {
            if let Outgoing::Input(input) = packet {
                assert_eq!(input.inputs & 1, 0, "no forward bit while dead");
            }
            assert!(
                !matches!(packet, Outgoing::Interact(_)),
                "no interaction packets while dead"
            );
        }
        assert_eq!(local.player().position[0], start[0]);
        assert_eq!(local.player().position[2], start[2]);
    }

    #[test]
    fn healing_releases_the_freeze() {
        let mut local = looking_down();
        dead(&mut local);
        local.apply_health(&SetHealth {
            health: 20.0,
            food: 20,
            saturation: 5.0,
        });
        assert!(!local.is_dead());
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        assert_eq!(interactions(&out).len(), 2);
    }
}
