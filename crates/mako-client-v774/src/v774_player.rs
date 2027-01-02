use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::v774_motion_sounds::{self, Motion, MotionKind, MotionSound, StepTracker};
use crate::v774_server_hud::uuid_string;
use crate::v774_sight::SightState;
use crate::v774_spectator_view::Watched;
use glam::DVec3;
use mako_physics_v774::Direction as Dir;
use mako_physics_v774::collision::{has_collision, push_block_boxes};
use mako_physics_v774::dig::{self, DigBlock, DigState};
use mako_physics_v774::{
    Aabb, AttackCooldown, BlockClick, BlockHit, BlockKind, BlockPhysicsTable, Boat, Click,
    ClickChanges, CollisionWorld, Dropped, EntityHit, EntityUse, EntityUseState, Glide, HeldAfter,
    Input, InteractionPacket, Interactor, ItemCooldowns, ItemUser, JumpCharge, LooseState,
    MAIN_HAND, MountKind, MountStats, MovePacket, OFF_HAND, PLAYER_RIDING_OFFSET, PickTarget,
    Player, Pose, Posture, Projectile, ProjectileKind, Pusher, Rear, RiderKeys, ServerState,
    SpinTarget, Spot, UseAction, UseContext, Viewer, WithBorder, WithEntityBoxes, WorldCollider,
    attack_knocks_back, attribute_value, boat_seat, clamp_to_boat, classify_block, click,
    click_changes, entity_hit_point, floats, held_item_key, mob_seat, movement_flags,
    passenger_attachment, pick_entity, pick_in_reach, raycast_pick_block_in, raycast_still_water,
    rider_keys, seat_offset, turn_with_boat, vehicle, view_vector, wire_is_alone, wire_state,
};
use mako_protocol::v774::PlaySender;
use mako_protocol::v774::entities::clientbound::{
    ACTION_UPDATE_GAME_MODE, EntityAttribute, RemoveMobEffect, UpdateAttributes, UpdateMobEffect,
    VehicleMove,
};
use mako_protocol::v774::entities::serverbound::{COMMAND_OPEN_INVENTORY, PlayerCommand};
use mako_protocol::v774::entities::serverbound::{Interact, InteractKind, PlayerAction};
use mako_protocol::v774::hud::clientbound::PlayerRotation;
use mako_protocol::v774::hud::serverbound::{
    DEBUG_TICK_TIMES, DebugSubscriptionRequest, PingRequest,
};
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataValue, Particle};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::{
    LookAtAnchor, PlayerLookAt, SectionBlocksUpdate, SetExperience, SetHealth, SyncPosition,
};
use mako_protocol::v774::play::serverbound::{
    ClientCommand, ClientTickEnd, ConfirmTeleport, MovePlayerPosRot, MovePlayerRot, MoveVehicle,
    PickItemFromBlock, PickItemFromEntity, PlayerAbilities, PlayerInput, PlayerLoaded, Pong,
    SetHeldSlot, SteerBoat,
};
use mako_protocol::v774::session::PlayEvent;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_render::first_person::{Bobbing, HandUse};
use mako_world_v774::hanging::Hanging;
use mako_world_v774::motion::wrap_degrees;
use mako_world_v774::worn::own_equippable;
use mako_world_v774::{
    AttributeInstance, BlockRegistry, Entity, ItemEntry, ItemRegistry, Motions, RawMotion,
    RegistryLookups, ReportNames, Team, Tool, Walk, World, WorldBorder, Worn, WornOn,
    motion_rules_for, placed_block_name, player_inventory_slot_to_menu_index,
    registry::holds_water, sizes,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;

use crate::ride_ready::{WALK_STEPS, Waiting, camel_pose, horse_standing};
use crate::v774_adventure;
use crate::v774_bob::{BobTick, ViewBob};
use crate::v774_border;
use crate::v774_command_block::{CommandBlockState, CommandTarget};
use crate::v774_effects::{EffectMarks, METADATA_EFFECT_PARTICLES, METADATA_EFFECTS_AMBIENT};
use crate::v774_game::entities::projectiles::server_state;
use crate::v774_hand::SWING_TICKS;
use crate::v774_hand_motion::{HandFrame, HandMotion, HandTick};
use crate::v774_item_attack::{self, HeldAttack};
use crate::v774_item_use::{self, HeldTool, HeldUse};
use crate::v774_own_teleport::OwnTeleport;
use crate::v774_particles;

mod click_sounds;
mod flying;
mod keys;

use click_sounds::{ClickSound, ItemSounds, default_sounds};
use keys::{Aim, Clicks, Screen, same_item};
pub use keys::{Key, WindowKey};
use mako_world_v774::flight::{DRAGON_PARTS, dragon_sits};

const TICK_US: u32 = 50_000;
const TICK_SECONDS: f32 = 0.05;
const MAX_TICKS_PER_FRAME: u32 = 10;
const MAX_PITCH_DEGREES: f32 = 90.0;
const ABILITY_INVULNERABLE: i8 = 1 << 0;
const ABILITY_FLYING: i8 = 1 << 1;
const ABILITY_MAY_FLY: i8 = 1 << 2;
const ABILITY_INSTABUILD: i8 = 1 << 3;
// Player Command actions since 1.21.6 (sneaking moved into Player Input).
const COMMAND_START_SPRINTING: i32 = 1;
const COMMAND_STOP_SPRINTING: i32 = 2;
const COMMAND_START_FALL_FLYING: i32 = 6;
/// The saddle's slot in Set Equipment (Minecraft Wiki, Java Edition protocol: Set Equipment).
const EQUIPMENT_SADDLE: u8 = 7;
/// Ticks a brush stays in use.
const BRUSH_USE_TICKS: f32 = 200.0;
/// The Entity Animation numbers of the two arm swings (Minecraft Wiki, Java Edition protocol).
const ANIMATE_MAIN_HAND: u8 = 0;
const ANIMATE_OFF_HAND: u8 = 3;
// Entity data indices of the player's own entity (Entity, then Player).
const COMMAND_LEAVE_BED: i32 = 0;
const METADATA_SHARED_FLAGS: u8 = 0;
const METADATA_AIR_SUPPLY: u8 = 1;
const METADATA_POSE: u8 = 6;
const METADATA_FROZEN_TICKS: u8 = 7;
const METADATA_ARROWS: u8 = 12;
const METADATA_STINGS: u8 = 13;
const METADATA_SLEEPING_POS: u8 = 14;
const METADATA_SCORE: u8 = 18;
const METADATA_ADDITIONAL_HEARTS: u8 = 17;
/// Living entity flags; bit 0 is "hand active" (an item in use).
const METADATA_LIVING_FLAGS: u8 = 8;
const MISS_DELAY_TICKS: u8 = 10;
const ATTACK_READY_MIN_PERIOD: f32 = 5.0;
/// Id of the movement speed modifier vanilla adds while sprinting.
const SPRINTING_MODIFIER: &str = "minecraft:sprinting";
const EFFECT_SPEED_MODIFIERS: [&str; 2] = ["minecraft:effect.speed", "minecraft:effect.slowness"];
const LIVING_FLAG_HAND_ACTIVE: u8 = 0x01;
const LIVING_FLAG_OFF_HAND: u8 = 0x02;
const LIVING_FLAG_SPIN_ATTACK: u8 = 0x04;
/// Shared entity flags bit 7: gliding with an elytra.
const SHARED_FLAG_ON_FIRE: u8 = 0x01;
const SHARED_FLAG_SPRINTING: u8 = 0x08;
const SHARED_FLAG_SWIMMING: u8 = 0x10;
const SHARED_FLAG_INVISIBLE: u8 = 0x20;
const SHARED_FLAG_GLOWING: u8 = 0x40;
const SHARED_FLAG_GLIDING: u8 = 0x80;
/// Entity data index: the entity does not fall.
const NO_GRAVITY: u8 = 5;
/// Entity data index of the entity a firework rocket is attached to.
const ROCKET_ATTACHED_TO: u8 = 9;
const END_CRYSTAL: &str = "minecraft:end_crystal";
const COMMAND_MINECART: &str = "minecraft:command_block_minecart";
/// The Entity Event that ends the own meal or drink.
const ENTITY_EVENT_USE_FINISHED: i8 = 9;
const REGISTRY_ENCHANTMENT: &str = "minecraft:enchantment";
const ROCKET: &str = "minecraft:firework_rocket";
/// Menu slot of the chest armour in the player inventory.
const HEAD_MENU_SLOT: usize = 5;
const CHEST_MENU_SLOT: usize = 6;
const LEGS_MENU_SLOT: usize = 7;
const FEET_MENU_SLOT: usize = 8;

pub const MAX_AIR_SUPPLY: i32 = 300;
const DEFAULT_MAX_HEALTH: f32 = 20.0;
const FULL_FOOD: i32 = 20;
const EFFECT_FLAG_AMBIENT: u8 = 0x01;
const GAME_EVENT_CHANGE_GAME_MODE: u8 = 3;
const EFFECT_FLAG_ICON: u8 = 0x04;
const EFFECT_FLAG_PARTICLES: u8 = 0x02;
/// The effect's screen distortion eases in (protocol documentation, Update Mob Effect).
const EFFECT_FLAG_BLEND: u8 = 0x08;
const EFFECT_INFINITE: i32 = -1;

/// A brush throws crumbs in the fifth tick of its use and every ten ticks from then on
/// (`1.21.11-particles-brush`, oracle run 52174212061). `used` does not count the running tick.
pub fn brush_stroke_due(used: u32) -> bool {
    used % 10 == 4
}

/// A mob effect on the local player as the Update Mob Effect packet describes it.
/// A bite of food the local player takes: the pieces it throws are made by the game, which knows
/// the item's colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EatCrumbs {
    pub eye: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub count: usize,
    pub item_id: i32,
}

/// A stroke of the local player's brush over a block, which throws pieces of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrushStroke {
    pub hit: BlockHit,
    pub yaw: f32,
    /// The left arm holds the brush: the off hand of somebody right-handed.
    pub left_arm: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveEffect {
    pub amplifier: i32,
    /// Ticks left, counted down by the client; -1 never runs out.
    pub duration: i32,
    pub ambient: bool,
    pub show_icon: bool,
    /// Flag 2: the effect swirls around the player.
    pub show_particles: bool,
}

/// The ticks each frame owes, as measured on the real client (`1.21.11-stall` traces): at most
/// ten run, the whole ticks above that are dropped and the fraction carries over.
#[derive(Debug, Clone, Copy, Default)]
pub struct TickClock {
    micros: u32,
}

impl TickClock {
    pub fn advance(&mut self, dt: f32) -> u32 {
        self.micros = self
            .micros
            .saturating_add((f64::from(dt.max(0.0)) * 1.0e6).round() as u32);
        let ticks = self.micros / TICK_US;
        self.micros %= TICK_US;
        ticks.min(MAX_TICKS_PER_FRAME)
    }

    pub fn partial(self) -> f32 {
        (self.micros as f32 / TICK_US as f32).clamp(0.0, 1.0)
    }
}

/// Milliseconds since the program started, which a ping carries there and back. The real client's
/// count from its start too: 26993 in the first ping 27 seconds after it (oracle run 52142511949).
pub fn clock_millis() -> i64 {
    i64::try_from(mako_client_base::startup::elapsed().as_millis()).unwrap_or(i64::MAX)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outgoing {
    Input(PlayerInput),
    Move(MovePacket),
    Abilities(PlayerAbilities),
    TickEnd(ClientTickEnd),
    /// The debug charts: whether the server's tick times are wanted.
    TickTimes(bool),
    PingRequest(PingRequest),
    Interact(InteractionPacket),
    Command(ClientCommand),
    PlayerCommand(PlayerCommand),
    SteerBoat(SteerBoat),
    MoveVehicle(MoveVehicle),
    ConfirmTeleport(ConfirmTeleport),
    Pong(Pong),
    PlayerLoaded(PlayerLoaded),
    PickBlock(PickItemFromBlock),
    PickEntity(PickItemFromEntity),
    CookieResponse,
    AcknowledgeConfiguration,
    Difficulty(mako_protocol::v774::hud::serverbound::ChangeDifficulty),
    /// No packet: the player is in the world of a Joined event, so the next tick is the first there.
    Joined,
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
            Self::TickEnd(ClientTickEnd) => sender.end_tick(),
            Self::TickTimes(on) => sender.send(&DebugSubscriptionRequest {
                samples: if *on {
                    vec![DEBUG_TICK_TIMES]
                } else {
                    Vec::new()
                },
            }),
            Self::PingRequest(packet) => sender.send(packet),
            Self::Interact(InteractionPacket::Attack(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::Swing(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::Action(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::UseItemOn(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::UseItem(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::HeldSlot(packet)) => sender.send(packet),
            Self::Command(packet) => sender.send(packet),
            Self::PlayerCommand(packet) => sender.send(packet),
            Self::SteerBoat(packet) => sender.send(packet),
            Self::MoveVehicle(packet) => sender.send(packet),
            Self::ConfirmTeleport(packet) => sender.send(packet),
            Self::Pong(packet) => sender.send(packet),
            Self::PlayerLoaded(packet) => sender.send(packet),
            Self::PickBlock(packet) => sender.send(packet),
            Self::PickEntity(packet) => sender.send(packet),
            Self::CookieResponse => sender.answer_cookie().map(drop),
            Self::AcknowledgeConfiguration => sender.acknowledge_configuration(),
            Self::Difficulty(packet) => sender.send(packet),
            Self::Joined => {
                sender.joined();
                Ok(())
            }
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
    /// Items that stab, need a charge or have their own reach.
    attacks: FxHashMap<Box<str>, HeldAttack>,
    /// Items that name the sound of their bite, their levelling or their stab.
    sounds: FxHashMap<Box<str>, ItemSounds>,
    /// What a used up item leaves in the hand (`use_remainder`): its name and count.
    remainders: FxHashMap<Box<str>, (Box<str>, i32)>,
    /// Items whose report name translation is a block. This keeps wheat, whose item and
    /// crop share the `minecraft:wheat` registry name, from counting as a placeable block.
    block_items: FxHashSet<Box<str>>,
    attributes: ReportNames,
    /// Network id of `minecraft:scale`, resolved once when the report names load.
    scale_attribute: Option<i32>,
    /// Network id of `minecraft:camera_distance`.
    camera_distance_attribute: Option<i32>,
    /// Network id of `minecraft:max_health`.
    max_health_attribute: Option<i32>,
    /// Network ids of `minecraft:movement_speed`, `jump_strength` and `step_height`, which the
    /// mounts the player steers move with.
    mount_attributes: [Option<i32>; 4],
    effects: ReportNames,
    items: ItemRegistry,
    /// The `max_damage` of durable items.
    max_damage: FxHashMap<Box<str>, i32>,
}

/// The data every player of this run shares.
static DIG_DATA: OnceLock<Arc<DigData>> = OnceLock::new();

/// Lends the item report of `dir` to the players of this run, which would read and parse the same
/// file again for the first of them. Later calls change nothing.
pub fn share_item_report(dir: &mako_assets::MinecraftDir, items: &ItemRegistry) {
    DIG_DATA.get_or_init(|| Arc::new(DigData::from_reports(dir, items)));
}

impl DigData {
    #[cfg(not(test))]
    fn shared() -> Arc<Self> {
        DIG_DATA.get_or_init(|| Arc::new(Self::load())).clone()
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
        Self::from_reports(&dir, &items)
    }

    /// `items` with the attribute and effect names of the reports in `dir`.
    fn from_reports(dir: &mako_assets::MinecraftDir, items: &ItemRegistry) -> Self {
        use crate::v774_game::VERSION_ID;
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
        Self::new(items, attributes, effects)
    }

    fn new(items: &ItemRegistry, attributes: ReportNames, effects: ReportNames) -> Self {
        let mut item_names = Vec::with_capacity(items.item_count());
        let mut tools = FxHashMap::default();
        let mut uses = FxHashMap::default();
        let mut attacks = FxHashMap::default();
        let mut sounds = FxHashMap::default();
        let mut remainders = FxHashMap::default();
        let mut max_damage = FxHashMap::default();
        let mut block_items = FxHashSet::default();
        for index in 0..items.item_count() {
            let Some(item) = u16::try_from(index)
                .ok()
                .and_then(|index| items.item(index))
            else {
                break;
            };
            item_names.push(item.name.as_str().into());
            if item.is_block_item() {
                block_items.insert(item.name.as_str().into());
            }
            if let Some(tool) = &item.tool {
                tools.insert(item.name.as_str().into(), tool.clone());
            }
            if let Some(max) = item
                .components
                .get("minecraft:max_damage")
                .and_then(Value::as_i64)
                .and_then(|max| i32::try_from(max).ok())
            {
                max_damage.insert(item.name.as_str().into(), max);
            }
            if let Some((left, count)) = v774_item_use::default_remainder(&item.components) {
                remainders.insert(item.name.as_str().into(), (left.into(), count));
            }
            let held_use = v774_item_use::default_use(&item.name, &item.components);
            if held_use != HeldUse::default() {
                uses.insert(item.name.as_str().into(), held_use);
            }
            let heard = default_sounds(&item.components);
            if heard != ItemSounds::default() {
                sounds.insert(item.name.as_str().into(), heard);
            }
            let attack = v774_item_attack::default_attack(&item.components);
            if attack != HeldAttack::default() {
                attacks.insert(item.name.as_str().into(), attack);
            }
        }
        let scale_attribute = (0..attributes.len()).find_map(|id| {
            let id = i32::try_from(id).ok()?;
            (attributes.name(id)? == "minecraft:scale").then_some(id)
        });
        let max_health_attribute = (0..attributes.len()).find_map(|id| {
            let id = i32::try_from(id).ok()?;
            (attributes.name(id)? == "minecraft:max_health").then_some(id)
        });
        let find = |wanted: &str| {
            (0..attributes.len()).find_map(|id| {
                let id = i32::try_from(id).ok()?;
                (attributes.name(id)? == wanted).then_some(id)
            })
        };
        let mount_attributes = [
            find("minecraft:movement_speed"),
            find("minecraft:jump_strength"),
            find("minecraft:step_height"),
            find("minecraft:max_health"),
        ];
        let camera_distance_attribute = find("minecraft:camera_distance");
        Self {
            item_names,
            tools,
            uses,
            attacks,
            sounds,
            remainders,
            block_items,
            attributes,
            scale_attribute,
            camera_distance_attribute,
            max_health_attribute,
            mount_attributes,
            effects,
            items: items.clone(),
            max_damage,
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

    fn is_block_item(&self, item_id: i32, lookups: &RegistryLookups) -> bool {
        self.item_name(item_id, lookups)
            .is_some_and(|name| self.block_items.contains(name))
    }

    /// What a click of the attack key does with `slot` in the main hand.
    fn held_attack(&self, slot: &Slot, lookups: &RegistryLookups) -> HeldAttack {
        if slot.is_empty() {
            return HeldAttack::default();
        }
        let base = self
            .item_name(slot.item_id, lookups)
            .and_then(|name| self.attacks.get(name))
            .copied()
            .unwrap_or_default();
        v774_item_attack::patched(base, slot)
    }

    fn stack_of(&self, name: &str, count: i32, lookups: &RegistryLookups) -> Option<Slot> {
        let id = (0..)
            .map_while(|id| self.item_name(id, lookups))
            .position(|item| item == name)?;
        Some(Slot {
            count,
            item_id: i32::try_from(id).ok()?,
            ..Slot::empty()
        })
    }

    /// What stays in the hand when the last of `slot` is used up.
    fn remainder(&self, slot: &Slot, lookups: &RegistryLookups) -> Slot {
        let own = slot.added.iter().find_map(|component| match component {
            DataComponent::UseRemainder(left) => Some((**left).clone()),
            _ => None,
        });
        own.or_else(|| {
            let (name, count) = self
                .remainders
                .get(self.item_name(slot.item_id, lookups)?)?;
            self.stack_of(name, *count, lookups)
        })
        .unwrap_or_else(Slot::empty)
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
        let mut held = v774_item_use::patched(base, slot);
        held.charge_ticks =
            v774_item_use::crossbow_charge_ticks(slot, |id| lookups.name(REGISTRY_ENCHANTMENT, id));
        held.spear = self
            .item_name(slot.item_id, lookups)
            .and_then(|name| v774_item_use::spear_windows(name, slot));
        if let UseAction::Trident {
            riptide,
            last_point,
        } = &mut held.action
        {
            *riptide =
                v774_item_use::riptide_level(slot, |id| lookups.name(REGISTRY_ENCHANTMENT, id));
            *last_point = self.on_last_point(slot, lookups);
        }
        held
    }

    fn on_last_point(&self, slot: &Slot, lookups: &RegistryLookups) -> bool {
        let max = self
            .item_name(slot.item_id, lookups)
            .and_then(|name| self.max_damage.get(name))
            .copied();
        v774_item_use::on_last_point(slot, max)
    }

    fn item(&self, stack: &Slot, lookups: &RegistryLookups) -> Option<&ItemEntry> {
        self.items.by_name(self.item_name(stack.item_id, lookups)?)
    }

    fn worn<'a>(&'a self, stack: &'a Slot, lookups: &RegistryLookups) -> Option<Worn<'a>> {
        Worn::of(self.item(stack, lookups), stack)
    }

    /// Whether `stack`, worn on `on`, is a glider that is not on its last durability point. Each
    /// equipment slot counts, whoever the stack is for (`1.21.11-wear-use`, `w01` to `w16`).
    fn glides(&self, stack: &Slot, on: WornOn, lookups: &RegistryLookups) -> bool {
        let usual = || {
            let item = self.item(stack, lookups);
            !stack.removed.contains(&GLIDER_COMPONENT)
                && item.is_some_and(|item| item.components.contains_key("minecraft:glider"))
        };
        !stack.is_empty()
            && (stack.added.contains(&DataComponent::Glider) || usual())
            && self.worn(stack, lookups).and_then(Worn::on) == Some(on)
            && !self.on_last_point(stack, lookups)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DigEffects {
    haste: u16,
    conduit_power: u16,
    mining_fatigue: u16,
}

impl DigEffects {
    /// Read off the hand in ten scenes with a sword (`1.21.11-shots-blow/h_*`, oracle run 52324386624).
    fn blow_ticks(self) -> i32 {
        let haste = i32::from(self.haste.max(self.conduit_power));
        if haste > 0 {
            (SWING_TICKS - haste).max(1)
        } else {
            SWING_TICKS + 2 * i32::from(self.mining_fatigue)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VitalSigns {
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
}

impl Default for VitalSigns {
    /// What the real client shows until the server says otherwise: full hearts and hunger
    /// (`state_reconfigure` in `scenarios/1.21.11-network`), saturation 5 (Minecraft Wiki, Hunger).
    fn default() -> Self {
        Self {
            health: 20.0,
            food: 20,
            saturation: 5.0,
        }
    }
}

/// The wire placed at `at` and the wires around it, which turn their arms to it at once.
fn plan_wire(
    view: &WorldCollider<'_>,
    at: [i32; 3],
    plan: &mut Vec<(mako_world_v774::BlockState, [i32; 3])>,
) {
    let registry = view.registry;
    let block = |x, y, z| view.world.block(x, y, z);
    let Some(placed) = wire_state(registry, block, at, "0") else {
        return;
    };
    plan.push((placed, at));
    let with_placed = |x, y, z| {
        if [x, y, z] == at {
            Some(placed)
        } else {
            view.world.block(x, y, z)
        }
    };
    let [x, y, z] = at;
    for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
        for dy in [-1, 0, 1] {
            let beside = [x + dx, y + dy, z + dz];
            let Some(state) = view.world.block(beside[0], beside[1], beside[2]) else {
                continue;
            };
            if registry.short_name(state) != Some("redstone_wire") {
                continue;
            }
            let power = registry.property(state, "power").unwrap_or("0");
            if let Some(joined) = wire_state(registry, with_placed, beside, power)
                && joined != state
            {
                plan.push((joined, beside));
            }
        }
    }
}

fn without_minecraft_prefix(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitUseResult {
    /// The block click did not finish this hand; its item use or the next hand follows.
    Pass,
    /// This hand consumed the click and swings in the same tick.
    Swing,
    /// This hand consumed the click without a swing (failed placement or a powered button).
    Fail,
    /// This hand consumed the click without a swing; food or a brush starts its use.
    Consume,
}

/// A dead player's body stays for 20 ticks.
const BODY_TICKS: u8 = 20;

/// Respawn data-kept mask bits (protocol wiki, Respawn).
const KEEP_ATTRIBUTES: u8 = 0x01;
pub const KEEP_METADATA: u8 = 0x02;

/// How fast the distortions build and the portal's fades, per tick.
const PORTAL_GAIN: f32 = 1.0 / 80.0;
const PORTAL_FADE: f32 = 1.0 / 20.0;
const NAUSEA_GAIN: f32 = 1.0 / 150.0;
const NAUSEA_FADE: f32 = 1.0 / 20.0;
/// Nausea fades once this many ticks or fewer are left.
const NAUSEA_LAST_TICKS: i32 = 60;
/// How far the view distortion turns per tick, degrees.
const PORTAL_TURN: f32 = 20.0;
const NAUSEA_TURN: f32 = 7.0;
/// The wire id of the `glider` component.
const GLIDER_COMPONENT: i32 = 34;

/// One tick inside or outside a portal: the distortion after it, and whether the portal is heard
/// beginning. It is only when nothing is left of the last time.
fn portal_step(strength: f32, inside: bool) -> (f32, bool) {
    let step = if inside { PORTAL_GAIN } else { -PORTAL_FADE };
    ((strength + step).clamp(0.0, 1.0), inside && strength == 0.0)
}

/// A block changed by the tool in the own hand: the level event whose particles show it,
/// its sound and the block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolUse {
    pub event: i32,
    pub at: [i32; 3],
}

/// What `item` does to the block called `block` when the click swings.
fn tool_use(item: &str, block: &str) -> Option<i32> {
    let item = item.strip_prefix("minecraft:").unwrap_or(item);
    if item == "honeycomb" {
        return Some(3003);
    }
    if !item.ends_with("_axe") {
        return None;
    }
    let oxidized = ["exposed_", "weathered_", "oxidized_"]
        .iter()
        .any(|stage| block.starts_with(stage));
    if block.starts_with("waxed_") {
        Some(3004)
    } else {
        oxidized.then_some(3005)
    }
}

pub struct LocalPlayer {
    charts: (bool, bool),
    tick_times_asked: bool,
    /// The portal and nausea distortion, `[last tick, this tick]` of each, 0 to 1.
    portal: [f32; 2],
    portal_began: bool,
    nausea: [f32; 2],
    sight: SightState,
    /// The angle of the distortion's turning axis, degrees, `[last tick, this tick]`.
    turn: [f32; 2],
    /// Ticks since joining, which turns the distortion.
    screen_ticks: u32,
    /// The first-person camera is in use, as the game last said (the spyglass zooms only then).
    first_person: bool,
    /// The other entities as the client has walked them since the server's last word.
    others: Motions,
    flying: flying::Flying,
    entity_id: i32,
    /// The player's own uuid, which tamed animals name as their owner.
    uuid: u128,
    /// The player list has this player in spectator mode.
    listed_spectator: bool,
    player: Player,
    previous: [f64; 3],
    positioned: bool,
    /// Join Game has come: ticks run. The server may place the player later than that.
    in_world: bool,
    /// The server took the player's own entity away: nothing but Client Tick End goes out.
    removed: bool,
    own_teleport: OwnTeleport,
    /// The dropped item without a stack the player sat on last.
    vanished: Option<i32>,
    skips_tick: bool,
    /// Time since the last tick in whole microseconds: a float clock rounds 0.05 s steps so
    /// that some calls run no tick and the next two.
    clock: TickClock,
    interactor: Interactor,
    interaction_scratch: Vec<InteractionPacket>,
    /// Scratch for crosshair raycasts; `crosshair_hit` only has `&self` in frame paths.
    raycast_scratch: RefCell<Vec<Aabb>>,
    clicks: Clicks,
    attack_held: bool,
    suppress_dig_continue: bool,
    /// Ticks after a miss in which a held attack key does nothing.
    miss_delay: u8,
    item_user: ItemUser,
    use_down: bool,
    attack_toggles: bool,
    use_toggles: bool,
    /// What the use key does with the main-hand stack.
    held_use: HeldUse,
    held_attack: HeldAttack,
    /// The hotbar slot the server last heard about. A tick starts by telling it a new one, so a
    /// number key, handled inside a tick, is told one tick later (`1.21.11-held-key`).
    sent_slot: i16,
    /// The slot whose name is shown: the one selected when the tick began.
    named_slot: i16,
    /// The ticks the HUD has not counted yet.
    hud_ticks: u32,
    /// The main-hand stack at the end of the last tick. A change restarts the attack charge.
    held: Slot,
    /// The stack that started the last dig.
    dig_tool: Slot,
    /// The item in the main hand when the last tick ended.
    last_held: i32,
    /// What the client's own drops and uses left in slots of the player menu, until the owner of
    /// the world puts it there.
    spent: Vec<(usize, Slot)>,
    /// The item a running use started with.
    using_id: i32,
    offhand: Slot,
    offhand_use: HeldUse,
    /// What the main hand and the off hand hold once their stack is used up.
    remainders: [Slot; 2],
    screen: Screen,
    /// The block a click of this tick broke at once.
    broken_now: Option<[i32; 3]>,
    /// The entity the last blow that lands a critical hit struck.
    crit_blow: Option<i32>,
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
    /// The attribute base values the server set, by attribute id: a Respawn keeps them even when
    /// it drops the modifiers.
    attribute_bases: BTreeMap<i32, f64>,
    absorption: f32,
    /// The arrows and the bee stings in the body.
    stuck: [i32; 2],
    /// The particles of the own effects, whether all are ambient, and whether the player is
    /// invisible, as the server says.
    effect_marks: (Vec<Particle>, bool, bool),
    air: i32,
    eyes_in_water: bool,
    status: BTreeMap<i32, ActiveEffect>,
    /// Entities close enough to push the player, gathered once a frame.
    pushing: Vec<i32>,
    pushers: Vec<Pusher>,
    /// Entities a running spin attack can touch, gathered with the pushers.
    spin_targets: Vec<SpinTarget>,
    /// Firework rockets attached to the player, which push it while it glides.
    rockets: u32,
    /// The player stands in the rain (set by the game from the weather and the biome).
    in_rain: bool,
    /// Boats near the player, solid to it like blocks (it stands on one after getting off).
    vehicle_boxes: Vec<Aabb>,
    /// The world border of the tick that runs.
    border: WorldBorder,
    /// The held attack key was last over what the player may not dig.
    kept_out: bool,
    /// The keys the player walked with in the last tick: a mount goes by them in the tick the
    /// player sits down (`walk_horse` in `1.21.11-mount-touch`).
    last_keys: RiderKeys,
    riding: Option<Riding>,
    /// Who sits on the player, by the server's last word, and with whoever sits on those.
    riders: Vec<i32>,
    aboard: Vec<i32>,
    /// Entity type names for the vehicle lookup when the world's registries have none.
    entity_names: Vec<String>,
    /// Vehicles near the player as the real client has them before anyone sits on them.
    waiting: Vec<Waiting>,
    on_fire: bool,
    glowing: bool,
    /// The bed the player lies in.
    bed: Option<[i32; 3]>,
    /// Ticks in bed up to 100; after waking it runs on to 110 while the darkness fades.
    sleep_ticks: u8,
    /// Ticks since the player died; its body is gone after `BODY_TICKS`.
    dead_ticks: u8,
    score: i32,
    view_bob: ViewBob,
    /// The field of view modifier before and after the last tick.
    fov: [f32; 2],
    fov_effects: f32,
    no_sprint_fov: bool,
    no_effects_fov: bool,
    speed_without_effects: Option<f64>,
    #[cfg(feature = "dev")]
    shot_partial: Option<f32>,
    hand_motion: HandMotion,
    /// Paddling a boat this tick: both hands lowered.
    hands_busy: bool,
    steps: StepTracker,
    motion_scratch: Vec<MotionKind>,
    motion_sounds: Vec<MotionSound>,
    eat_crumbs: Vec<EatCrumbs>,
    brush_strokes: Vec<BrushStroke>,
    click_sounds: Vec<ClickSound>,
    left_handed: bool,
    tick_count: u64,
    /// Ticks the world ran, also while the player does not move, and at which of them each
    /// entity came.
    world_ticks: i64,
    spawned: BTreeMap<i32, i64>,
    /// The loading terrain screen is up: ticks send only Client Tick End (see `begin_loading`).
    loading: bool,
    /// The entity the camera sits in instead of the player.
    view: Option<Watched>,
    /// The block the last placement check expects to set, for its sound.
    placed: Cell<Option<(mako_world_v774::BlockState, [i32; 3])>>,
    /// What the own hand did to a block with a tool, until the game plays it.
    tool_use: Option<ToolUse>,
    /// The server says the player is an operator.
    operator: bool,
    command_target: Option<CommandTarget>,
    /// The cells the last placement check works out for a block whose state depends on the
    /// click (stairs, slabs, logs, doors, beds, trapdoors, buttons, rails), as the real client
    /// shows them at once.
    placed_plan: RefCell<Vec<(mako_world_v774::BlockState, [i32; 3])>>,
    /// What the click being looked at changes in a clicked block.
    clicked: RefCell<ClickChanges>,
    /// Blocks this client placed itself and shows at once, before the server answers.
    predicted_placements: Vec<(mako_world_v774::BlockState, [i32; 3], i32)>,
    block_predictions: BlockPredictions,
    /// The cells of `predicted_placements`, shared with the view a tick moves in.
    predicted_cells: Arc<PlacedCells>,
    /// The blocks the player broke in the last `advance`, with the state each had.
    broken: Vec<([i32; 3], mako_world_v774::BlockState)>,
}

/// The equipment slot of a happy ghast's harness.
const EQUIPMENT_BODY: u8 = 6;
/// Entity data index: a happy ghast told to stay.
const GHAST_STAYS_STILL: u8 = 18;
/// Entity data index and bit: a pet that has an owner.
const PET_FLAGS: u8 = 17;
const PET_TAMED: i8 = 0x04;
/// The look of a player the server has not placed yet (`join_late_position` in `1.21.11-network`).
const START_YAW: f32 = -180.0;
const DROPPED_ITEM: &str = "minecraft:item";
/// Entity data index: what a dropped item is.
const DROPPED_STACK: u8 = 8;
/// How many entities have their age counted.
const MAX_AGES: usize = 16_384;
/// A teleported vehicle walks to its new place in this many ticks.
const TELEPORT_STEPS: u32 = 3;

fn is_tame_pet(entity: &Entity) -> bool {
    matches!(
        entity.metadata.get(&PET_FLAGS),
        Some(EntityDataValue::Byte(flags)) if flags & PET_TAMED != 0
    )
}

/// Whether getting on turns the rider the way the mount's head faces.
fn is_horse_family(name: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    matches!(
        MountKind::of(short),
        Some(MountKind::Horse | MountKind::Camel)
    ) || matches!(short, "llama" | "trader_llama")
}

/// Where the rider of a vehicle the server moves sits: over, ahead of and beside its feet.
fn passive_seat(mount: &Mount<'_>) -> (f64, f64, f64) {
    if vehicle::is_boat(mount.name) {
        let (up, forward) = boat_seat(mount.name, mount.index, mount.count);
        return (f64::from(up), forward, 0.0);
    }
    if let Some(seat) = mob_seat(mount.name, mount.index, mount.count) {
        return seat;
    }
    // Boats and minecarts are pinned by traces; anything else seats the rider on its top
    // (an armor stand and a dropped item, `ride_*` in `1.21.11-network`).
    let up = passenger_attachment(mount.name).unwrap_or_else(|| {
        sizes::entity_size(mount.name).map_or(0.0, |size| f64::from(size.height))
    });
    (up, 0.0, 0.0)
}

/// Further than this a teleported vehicle is put there at once (`boat_tp_far`, `horse_tp`).
fn too_far(from: [f64; 3], to: [f64; 3]) -> bool {
    let apart: f64 = (0..3).map(|axis| (to[axis] - from[axis]).powi(2)).sum();
    apart > 4096.0
}

/// The vehicle the server seated the local player on.
#[derive(Debug, Clone, PartialEq)]
struct Riding {
    vehicle_id: i32,
    kind: RideKind,
    /// How many times the server had set the vehicle's motion when this was last looked at.
    motions: u32,
    teleports: u32,
    seatings: u32,
    /// A teleport too far to walk to: say where the vehicle is now.
    answer_teleport: bool,
    /// The vehicle's chunk is not there. The real client moves neither it nor its rider then and
    /// sends only the end of the tick (`void.json` in `scenarios/1.21.11-network`).
    adrift: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum RideKind {
    /// The rider steers the boat here and reports where it went.
    Boat(Box<Boat>),
    /// The rider steers a saddled horse, camel, pig, strider or nautilus here and reports where it
    /// went.
    Mount(Box<MountRide>),
    /// The server moves the vehicle; the rider sits on it.
    Passive(Box<PassiveRide>),
}

impl RideKind {
    fn position(&self) -> [f64; 3] {
        match self {
            Self::Boat(boat) => boat.position,
            Self::Mount(ride) => ride.mount.position,
            Self::Passive(ride) => ride.at,
        }
    }
}

/// A vehicle the server moves: the client walks it to each new place like any other entity and
/// seats the rider on that (`1.21.11-ride-finish` `horse_bare`, `camel_bare`, `llama_bare`).
#[derive(Debug, Clone, PartialEq)]
struct PassiveRide {
    at: [f64; 3],
    yaw: f32,
    glide: Glide,
    /// The place, yaw and packet count the walk was started for.
    seen: ([f64; 3], f32, u32),
    /// The rider's feet over, ahead of and beside the vehicle's.
    seat: (f64, f64, f64),
    /// Set on a camel, whose seat goes down and up with it.
    camel: Option<Posture>,
    last_pose: Option<i64>,
    rear: Rear,
    last_standing: bool,
    boat: bool,
    /// Set on a strider, whose rider goes up and down with its walk.
    walk: Option<Walk>,
    /// A dropped item under the player falls on its own (`ride_item`).
    dropped: Option<Dropped>,
    /// A thrown item, arrow or trident under the player flies on its own between the server's
    /// updates.
    flight: Option<Projectile>,
}

impl PassiveRide {
    fn new(mount: &Mount<'_>, waiting: Option<&Waiting>) -> Self {
        let camel = (MountKind::of(mount.name) == Some(MountKind::Camel)).then(|| {
            waiting.map_or_else(
                || Posture::settled(mount.pose.is_some_and(|at| at < 0)),
                Waiting::posture,
            )
        });
        // A move that came after the seat in the same batch is walked to as well.
        let glide = waiting.map_or(Glide::NONE, |waiting| {
            if waiting.places() == mount.places {
                waiting.glide()
            } else {
                Glide::new(mount.position, WALK_STEPS).turning(mount.yaw)
            }
        });
        Self {
            at: waiting.map_or(mount.position, Waiting::position),
            yaw: waiting.map_or(mount.yaw, Waiting::yaw),
            glide,
            seen: (mount.position, mount.yaw, mount.places),
            seat: passive_seat(mount),
            camel,
            last_pose: mount.pose,
            rear: waiting.map_or_else(Rear::default, Waiting::rear),
            last_standing: mount.standing,
            boat: vehicle::is_boat(mount.name),
            walk: (MountKind::of(mount.name) == Some(MountKind::Strider))
                .then(|| mount.shown.map_or_else(Walk::default, |shown| shown.walk)),
            dropped: (mount.name == DROPPED_ITEM)
                .then(|| Dropped::aged(mount.id, mount.age, mount.loose())),
            flight: mount
                .flight
                .map(|(kind, server)| Projectile::new(kind, server, mount.yaw, mount.pitch)),
        }
    }

    /// Takes the server's latest numbers for the vehicle.
    fn follow(&mut self, mount: &Mount<'_>) {
        let seen = (mount.position, mount.yaw, mount.places);
        // The item is there at once and falls on from there (`ride_item_moved`).
        if let Some(item) = &mut self.dropped {
            item.sync(mount.loose());
        }
        if let (Some(flight), Some((_, server))) = (&mut self.flight, mount.flight) {
            flight.sync(server);
        }
        if seen != self.seen {
            self.seen = seen;
            self.glide = Glide::new(mount.position, WALK_STEPS).turning(mount.yaw);
        }
        self.seat = passive_seat(mount);
        if mount.standing != self.last_standing {
            self.last_standing = mount.standing;
            self.rear.set(mount.standing);
        }
        if mount.pose != self.last_pose {
            self.last_pose = mount.pose;
            let sitting = mount.pose.is_some_and(|at| at < 0);
            if let Some(posture) = &mut self.camel
                && posture.sitting != sitting
            {
                *posture = Posture { sitting, age: 0 };
            }
        }
    }

    /// One game tick: the rider's feet afterwards.
    fn tick(&mut self, world: &impl CollisionWorld) -> [f64; 3] {
        let from = self.at;
        if let Some(item) = &mut self.dropped {
            item.tick(world, &mut Vec::new());
            self.at = item.position();
        } else if let Some(flight) = &mut self.flight {
            flight.tick(world, None, &mut Vec::new());
            self.at = flight.position();
        } else {
            self.glide
                .step(&mut self.at, &mut self.yaw, &mut 0.0, |_| true);
        }
        let (mut up, mut forward, side) = self.seat;
        if let Some(walk) = &mut self.walk {
            walk.step(from, self.at);
            up += walk.strider_lift();
        }
        self.rear.tick();
        let (lift, back) = self.rear.seat();
        up += lift;
        forward += back;
        if let Some(posture) = &mut self.camel {
            posture.age = posture.age.saturating_add(1);
            up = posture.seat_up();
        }
        let (dx, dz) = seat_offset(self.yaw, forward, side);
        let [x, y, z] = self.at;
        [x + dx, y + up - PLAYER_RIDING_OFFSET, z + dz]
    }

    fn boat_yaw(&self) -> Option<f32> {
        self.boat.then_some(self.yaw)
    }
}

/// A mob the local player steers: the mob's physics, the rider's jump charge and what the
/// mob's entity data said last, so a change is applied once.
#[derive(Debug, Clone, PartialEq)]
struct MountRide {
    mount: mako_physics_v774::Mount,
    charge: JumpCharge,
    /// Where the rider's feet sit above the mob's feet and how far forward.
    seat: (f64, f64),
    last_boost: Option<i32>,
    last_cold: Option<bool>,
    last_pose: Option<i64>,
    last_standing: bool,
    /// The rider sprints (camels only).
    sprint: bool,
}

impl MountRide {
    /// The server's mob at its place, with the motion the server last gave it.
    fn new(at: &Mount<'_>, drive: &Drive, waiting: Option<&Waiting>, keys: RiderKeys) -> Self {
        let mut mount = mako_physics_v774::Mount::new(
            drive.kind,
            at.position,
            drive.velocity,
            at.yaw,
            at.pitch,
            drive.size,
            drive.stats,
        );
        mount.on_ground = drive.on_ground;
        mount.set_cold(drive.cold.unwrap_or(false));
        mount.set_keys(keys);
        mount.walk = at.shown.map_or_else(Walk::default, |shown| shown.walk);
        if let Some(waiting) = waiting {
            waiting.carry_into(&mut mount);
        }
        if drive.kind == MountKind::Camel {
            mount.posture = Some(waiting.map_or_else(
                || Posture::settled(drive.pose.is_some_and(|at| at < 0)),
                Waiting::posture,
            ));
        }
        Self {
            mount,
            charge: JumpCharge::default(),
            seat: drive.seat,
            last_boost: drive.boost,
            last_cold: drive.cold,
            last_pose: drive.pose,
            last_standing: drive.standing,
            sprint: false,
        }
    }

    /// The rider's feet on this mob.
    fn rider_position(&self) -> [f64; 3] {
        let [x, y, z] = self.mount.position;
        let up = self.mount.posture.map_or(self.seat.0, Posture::seat_up) + self.mount.walk_lift();
        let (lift, back) = self.mount.rear.seat();
        let (dx, dz) = seat_offset(self.mount.yaw, self.seat.1 + back, 0.0);
        [x + dx, y + up + lift - PLAYER_RIDING_OFFSET, z + dz]
    }

    /// Takes the server's latest numbers for this mob; a changed boost or cold flag applies once.
    fn follow(&mut self, drive: &Drive) {
        self.mount.stats = drive.stats;
        if drive.standing != self.last_standing {
            self.last_standing = drive.standing;
            self.mount.rear.set(drive.standing);
        }
        if drive.boost != self.last_boost {
            if let Some(total) = drive.boost {
                self.mount.boost(total);
            }
            self.last_boost = drive.boost;
        }
        if drive.cold != self.last_cold {
            self.mount.set_cold(drive.cold.unwrap_or(false));
            self.last_cold = drive.cold;
        }
        if drive.pose != self.last_pose {
            let sitting = drive.pose.is_some_and(|at| at < 0);
            if self.mount.posture.is_some_and(|p| p.sitting != sitting) {
                self.mount.posture = Some(Posture { sitting, age: 0 });
            }
            self.last_pose = drive.pose;
        }
    }
}

/// What the entity store says about a mob the player could steer: set when the mob follows the
/// rider (saddled, and the item held for a pig or a strider).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drive {
    kind: MountKind,
    stats: MountStats,
    size: (f32, f32),
    seat: (f64, f64),
    velocity: [f64; 3],
    on_ground: bool,
    /// The server's standing flag on a horse.
    standing: bool,
    boost: Option<i32>,
    cold: Option<bool>,
    /// A camel's last change of posture: negative while it sits.
    pose: Option<i64>,
}

/// A vehicle the local player sits on, as the entity store has it this frame.
struct Mount<'a> {
    id: i32,
    name: &'a str,
    position: [f64; 3],
    yaw: f32,
    steers: bool,
    /// Set when the player steers a mob with its own physics.
    drive: Option<Drive>,
    /// The motion the server last gave the vehicle and how many times it has.
    velocity: [f64; 3],
    motions: u32,
    on_ground: bool,
    /// The ticks since the entity came into the world.
    age: i64,
    no_gravity: bool,
    /// A dropped item without a stack, which the real client takes away on its next tick.
    vanishes: bool,
    pitch: f32,
    head_yaw: f32,
    /// How the client shows it.
    shown: Option<RawMotion>,
    /// A camel's last change of posture: negative while it sits.
    pose: Option<i64>,
    /// The server's standing flag on a horse.
    standing: bool,
    places: u32,
    teleports: u32,
    seatings: u32,
    /// The player's place in the passenger list and its length.
    index: usize,
    count: usize,
    /// Set on a projectile, which the client flies itself.
    flight: Option<(ProjectileKind, ServerState)>,
}

impl Mount<'_> {
    /// What the server last said about it, for a thing that falls on its own.
    fn loose(&self) -> LooseState {
        LooseState {
            position: self.position,
            velocity: self.velocity,
            places: self.places,
            motions: self.motions,
            on_ground: self.on_ground,
            no_gravity: self.no_gravity,
        }
    }
}

/// Whether the player list has this player in spectator mode.
fn is_spectating(world: &World, entity: &mako_world_v774::Entity) -> bool {
    let info = world.players.get(entity.uuid);
    info.is_some_and(|info| info.game_mode == PLAYER_SPECTATOR)
}

/// Entities further than this on x or z cannot reach the player's box.
const PUSH_REACH: f64 = 4.0;
/// How far past its box a boat pushes: 0.199 to the side does, 0.2005 does not, and a head must be
/// 0.011 above its bottom, 0.009 is not enough (`boat_sides`, `boat_bottoms`).
const BOAT_PUSH_REACH: [f64; 3] = [0.2, -0.01, 0.2];
/// Boats and mobs this near on x or z are followed until the player sits on one.
const WATCH_REACH: f64 = 16.0;
const GAME_MODE_CREATIVE: i8 = 1;
const GAME_MODE_ADVENTURE: i8 = 2;
const GAME_MODE_SPECTATOR: i8 = 3;
const PLAYER_SPECTATOR: i32 = 3;
const LIVING_HEALTH: u8 = 9;
// Team collision rules in protocol order (Minecraft Wiki, Scoreboard: collisionRule).
const COLLISION_NEVER: i32 = 1;
const PUSH_OTHER_TEAMS: i32 = 2;
const PUSH_OWN_TEAM: i32 = 3;

/// Whether whoever is on `theirs` pushes the player on `mine`: either team's rule can forbid it,
/// for players, mobs and boats alike (`1.21.11-push-teams`).
pub fn teams_collide(mine: Option<&Team>, theirs: Option<&Team>) -> bool {
    let same = matches!((mine, theirs), (Some(a), Some(b)) if a.name == b.name);
    [mine, theirs].into_iter().flatten().all(|team| {
        !matches!(
            (team.collision_rule, same),
            (COLLISION_NEVER, _) | (PUSH_OTHER_TEAMS, false) | (PUSH_OWN_TEAM, true)
        )
    })
}

/// The name of an entity type: the server's, else that of the client's own list `names`.
fn vehicle_name<'a>(world: &'a World, names: &'a [String], kind: i32) -> Option<&'a str> {
    world
        .registries
        .entity_type_name(kind)
        .or_else(|| names.get(usize::try_from(kind).ok()?).map(String::as_str))
}

impl Default for LocalPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalPlayer {
    /// Keeps what the real client does to a boat or a rideable mob near the player before the
    /// player sits on it, so the first ridden tick starts from the same state. `near` are the
    /// other entities within `WATCH_REACH`.
    fn watch_vehicles(&mut self, world: &World, names: &[String], near: &[&Entity]) {
        if self.riding.is_some() {
            self.waiting.clear();
            return;
        }
        for waiting in &mut self.waiting {
            waiting.seen = false;
        }
        for &entity in near {
            let Some(name) = vehicle_name(world, names, entity.kind) else {
                continue;
            };
            let boat = vehicle::is_boat(name);
            let ridden_along = ["llama", "minecart"]
                .iter()
                .any(|kind| name.ends_with(kind));
            if !boat && !ridden_along && MountKind::of(name).is_none() {
                continue;
            }
            let aboard = entity.passengers.contains(&self.entity_id);
            match self
                .waiting
                .iter_mut()
                .find(|waiting| waiting.id == entity.id)
            {
                Some(waiting) => waiting.observe(entity, aboard),
                None => {
                    let mut waiting = Waiting::new(entity, boat, aboard);
                    // One that has had ticks is where it is now (`boat_moved_far_off`,
                    // `boat_again_at_once` in `1.21.11-border-last`).
                    if self.others.of(entity).is_none()
                        && let Some(place) = world.entities.first_place(entity.id)
                    {
                        waiting.start_at(place);
                    }
                    self.waiting.push(waiting);
                }
            }
        }
        self.waiting.retain(|waiting| waiting.seen);
    }

    /// Collects the entities that push the player this frame: living mobs,
    /// players outside spectator mode whose teams collide, boats and
    /// minecarts, near the player. Nothing pushes a spectator or a rider.
    /// Reads this frame's entities: the vehicle the player sits on (from Set Passengers, at
    /// any distance), the boats it can stand on and the entities that push it.
    pub fn gather_pushers(&mut self, world: &World, local_name: &str) {
        self.pushing.clear();
        self.spin_targets.clear();
        self.vehicle_boxes.clear();
        self.rockets = 0;
        self.list_aboard(world);
        let names = std::mem::take(&mut self.entity_names);
        let [px, _, pz] = self.player.position;
        // One pass over all entities; most are far away and of no use to the rest.
        let mut under_player = None;
        let mut near = Vec::new();
        for entity in world.entities.iter() {
            if under_player.is_none() && entity.passengers.contains(&self.entity_id) {
                under_player = vehicle_name(world, &names, entity.kind).map(|name| (entity, name));
            }
            let [x, _, z] = entity.position;
            if entity.id == self.entity_id
                || (x - px).abs() > WATCH_REACH
                || (z - pz).abs() > WATCH_REACH
            {
                continue;
            }
            near.push(entity);
        }
        self.watch_vehicles(world, &names, &near);
        let weightless = under_player.is_some_and(|(entity, _)| {
            entity.metadata.get(&NO_GRAVITY) == Some(&EntityDataValue::Boolean(true))
        });
        let mount = under_player.map(|(entity, name)| Mount {
            id: entity.id,
            name,
            position: entity.position,
            yaw: entity.yaw,
            steers: entity.passengers.first() == Some(&self.entity_id),
            drive: self.drive_of(world, entity, name),
            velocity: entity.velocity,
            motions: entity.motions,
            on_ground: entity.on_ground,
            age: self
                .spawned
                .get(&entity.id)
                .map_or(0, |at| self.world_ticks - at),
            no_gravity: weightless,
            vanishes: name == DROPPED_ITEM
                && !matches!(entity.metadata.get(&DROPPED_STACK),
                    Some(EntityDataValue::ItemStack(stack)) if !stack.is_empty()),
            pitch: entity.pitch,
            head_yaw: entity.head_yaw,
            shown: self.others.of(entity).map(|motion| motion.raw()),
            pose: camel_pose(entity),
            standing: horse_standing(entity),
            places: entity.places,
            teleports: entity.teleports,
            seatings: entity.seatings,
            index: entity
                .passengers
                .iter()
                .position(|id| *id == self.entity_id)
                .unwrap_or(0),
            count: entity.passengers.len(),
            flight: ProjectileKind::of_entity(name).map(|kind| (kind, server_state(entity))),
        });
        // The tick the item goes away is lost to its rider (`ride_in_limbo`).
        if let Some(gone) = mount.as_ref().filter(|mount| mount.vanishes)
            && self.vanished.replace(gone.id) != Some(gone.id)
        {
            self.skips_tick = true;
        }
        self.update_mount(mount.filter(|mount| !mount.vanishes));
        if let Some(Riding {
            kind: RideKind::Boat(boat),
            ..
        }) = &mut self.riding
        {
            boat.weightless = weightless;
        }
        self.entity_names = names;
        if self.riding.is_some() {
            self.gather_obstacles(world);
            return;
        }
        if self.listed_spectator || !self.in_world {
            return;
        }
        let board = &world.ui.scoreboard;
        let mut mine = None;
        for entity in world.entities.iter() {
            let Some(name) = world.registries.entity_type_name(entity.kind) else {
                continue;
            };
            // The server's place for a rocket falls behind a fast glider (`glide_hit`).
            if name == ROCKET {
                if entity.metadata.get(&ROCKET_ATTACHED_TO)
                    == Some(&EntityDataValue::OptionalUnsignedInt(Some(self.entity_id)))
                {
                    self.rockets += 1;
                }
                continue;
            }
            let [x, y, z] = self.place_of(entity);
            if entity.id == self.entity_id
                || (x - px).abs() > PUSH_REACH
                || (z - pz).abs() > PUSH_REACH
                || self.aboard.contains(&entity.id)
            {
                continue;
            }
            if self.player.spin_ticks > 0 {
                self.add_spin_target(world, entity, name);
            }
            if (vehicle::is_boat(name) || name == "minecraft:shulker")
                && let Some(size) = sizes::entity_size(name)
            {
                self.vehicle_boxes
                    .push(Aabb::from_feet(x, y, z, size.width, size.height));
            }
            if !sizes::pushes_player(name) {
                continue;
            }
            if matches!(entity.metadata.get(&LIVING_HEALTH), Some(EntityDataValue::Float(h)) if *h <= 0.0)
            {
                continue;
            }
            let player = (name == "minecraft:player")
                .then(|| world.players.get(entity.uuid))
                .flatten();
            if player.is_some() && is_spectating(world, entity) {
                continue;
            }
            let mine = *mine.get_or_insert_with(|| board.team_of(local_name));
            let theirs = match player {
                Some(info) => board.team_of(&info.name),
                None => board.team_of(&uuid_string(entity.uuid)),
            };
            if !teams_collide(mine, theirs) {
                continue;
            }
            // Whoever has no ticks pushes nobody (`push_walk_frozen` and `push_stand_frozen` in
            // `1.21.11-tick`, oracle run 52309040229).
            if world.ui.ticking.still() && !world.runs_frozen(entity, self.entity_id) {
                continue;
            }
            self.pushing.push(entity.id);
        }
    }

    /// Whoever the player carries, in stacks too, is not in its way: a shulker on its head stops no
    /// jump (`shulker_on_own_head` in `1.21.11-carried-clicks`).
    fn list_aboard(&mut self, world: &World) {
        self.aboard.clear();
        self.aboard.extend_from_slice(&self.riders);
        let mut next = 0;
        while let Some(&id) = self.aboard.get(next) {
            next += 1;
            for rider in world
                .entities
                .get(id)
                .into_iter()
                .flat_map(|e| &e.passengers)
            {
                if !self.aboard.contains(rider) {
                    self.aboard.push(*rider);
                }
            }
        }
    }

    /// What a steered vehicle bumps into besides blocks: boats and shulkers, and for a boat
    /// every living entity too (`1.21.11-ride-finish` `boat_into_pig`, `horse_into_pig`).
    fn gather_obstacles(&mut self, world: &World) {
        let Some(Riding {
            vehicle_id, kind, ..
        }) = &self.riding
        else {
            return;
        };
        let (at, boat) = match kind {
            RideKind::Boat(boat) => (boat.position, true),
            RideKind::Mount(ride) => (ride.mount.position, false),
            RideKind::Passive(_) => return,
        };
        let vehicle_id = *vehicle_id;
        let riders = world.entities.get(vehicle_id).map(|e| &e.passengers);
        for entity in world.entities.iter() {
            // Whoever sits on something is there, not where it got on (`boat_where_others_mounted`
            // and `boat_under_a_seat` in `1.21.11-carried-boats`).
            let [x, y, z] = self.others.server_place(entity);
            if entity.id == vehicle_id
                || entity.id == self.entity_id
                || riders.is_some_and(|riders| riders.contains(&entity.id))
                || self.aboard.contains(&entity.id)
                || (x - at[0]).abs() > PUSH_REACH
                || (z - at[2]).abs() > PUSH_REACH
            {
                continue;
            }
            let Some(name) = world.registries.entity_type_name(entity.kind).or_else(|| {
                self.entity_names
                    .get(usize::try_from(entity.kind).ok()?)
                    .map(String::as_str)
            }) else {
                continue;
            };
            let solid = vehicle::is_boat(name)
                || name.ends_with("shulker")
                || boat && sizes::is_living(name);
            let Some(size) = sizes::entity_size(name).filter(|_| solid) else {
                continue;
            };
            if matches!(entity.metadata.get(&LIVING_HEALTH), Some(EntityDataValue::Float(h)) if *h <= 0.0)
            {
                continue;
            }
            let (width, height) = self.box_size(name, entity, size);
            self.vehicle_boxes
                .push(Aabb::from_feet(x, y, z, width, height));
        }
    }

    /// The width and height of an entity's box: a player's follows its pose (entity data index 6)
    /// and scale attribute, the rest use the size table.
    fn box_size(
        &self,
        name: &str,
        entity: &mako_world_v774::Entity,
        size: sizes::EntitySize,
    ) -> (f32, f32) {
        if mako_physics_v774::pose::is_posed_player(name) {
            let scale = self
                .dig_data
                .scale_attribute
                .and_then(|id| entity.attributes.get(&id))
                .map_or(1.0, |scale| attribute_value("scale", scale) as f32);
            let dims = mako_physics_v774::pose::remote_dimensions(entity, scale);
            (dims.width, dims.height)
        } else {
            (size.width, size.height)
        }
    }

    /// A non-spectator entity the spin attack can touch, with its box.
    fn add_spin_target(&mut self, world: &World, entity: &mako_world_v774::Entity, name: &str) {
        let Some(size) = sizes::entity_size(name) else {
            return;
        };
        if name == "minecraft:player" && is_spectating(world, entity) {
            return;
        }
        let [x, y, z] = self.place_of(entity);
        let (width, height) = self.box_size(name, entity, size);
        self.spin_targets.push(SpinTarget {
            bounds: Aabb::from_feet(x, y, z, width, height),
            living: sizes::is_living(name),
        });
    }

    /// Whether the mob follows its rider, and the numbers it moves with. A mob that is not
    /// saddled, not known (an attribute the server never sent) or a pig or strider without its
    /// stick in hand stays with the server.
    fn drive_of(
        &self,
        world: &World,
        entity: &mako_world_v774::Entity,
        name: &str,
    ) -> Option<Drive> {
        let kind = MountKind::of(name)?;
        let gear = if kind == MountKind::HappyGhast {
            EQUIPMENT_BODY
        } else {
            EQUIPMENT_SADDLE
        };
        if entity.equipment.get(&gear)?.is_empty() {
            return None;
        }
        if kind == MountKind::HappyGhast
            && entity.metadata.get(&GHAST_STAYS_STILL) == Some(&EntityDataValue::Boolean(true))
        {
            return None;
        }
        // The real client leaves a saddled nautilus nobody tamed to the server (`nautilus_swim` of
        // `1.21.11-ride-finish`), and steers a tamed one (`1.21.11-ride-nautilus`).
        if kind == MountKind::Nautilus && !is_tame_pet(entity) {
            return None;
        }
        if let Some(item) = kind.steering_item() {
            let held = self
                .dig_data
                .item_name(self.held.item_id, &world.registries);
            if self.held.is_empty() || held != Some(item) {
                return None;
            }
        }
        let [speed_id, jump_id, step_id, _] = self.dig_data.mount_attributes;
        let attribute = |id: Option<i32>, name: &str| {
            id.and_then(|id| entity.attributes.get(&id))
                .map(|instance| attribute_value(name, instance))
        };
        let (defaults, _) = mako_physics_v774::default_stats(name)?;
        let stats = MountStats {
            speed: attribute(speed_id, "movement_speed").unwrap_or(defaults.speed),
            jump_strength: attribute(jump_id, "jump_strength").unwrap_or(defaults.jump_strength),
            step_height: attribute(step_id, "step_height").unwrap_or(defaults.step_height),
        };
        let size = sizes::entity_size(name)?;
        let int_data = |index: u8| match entity.metadata.get(&index) {
            Some(EntityDataValue::Int(value)) => Some(*value),
            _ => None,
        };
        let boosted = matches!(kind, MountKind::Pig | MountKind::Strider);
        Some(Drive {
            kind,
            stats,
            size: (size.width, size.height),
            seat: kind.seat(name),
            velocity: [0.0; 3],
            on_ground: entity.on_ground,
            standing: kind == MountKind::Horse && horse_standing(entity),
            boost: if boosted {
                int_data(mako_physics_v774::mount::BOOST_DATA_INDEX)
            } else {
                None
            },
            cold: match entity
                .metadata
                .get(&mako_physics_v774::mount::STRIDER_COLD_INDEX)
            {
                Some(EntityDataValue::Boolean(cold)) if kind == MountKind::Strider => Some(*cold),
                _ => None,
            },
            pose: camel_pose(entity).filter(|_| kind == MountKind::Camel),
        })
    }

    /// Gets on, follows or gets off the vehicle the server says the player sits on. The
    /// client never gets off by itself: sneaking only tells the server.
    fn update_mount(&mut self, mount: Option<Mount<'_>>) {
        let Some(mount) = mount else {
            self.riding = None;
            return;
        };
        let boat = vehicle::is_boat(mount.name);
        let steered = mount.steers && boat;
        let drive = mount.drive.filter(|_| mount.steers);
        let (boarding, seated_again) = match &self.riding {
            Some(riding) if riding.vehicle_id == mount.id => {
                (false, riding.seatings != mount.seatings)
            }
            _ => (true, false),
        };
        let kept = match &mut self.riding {
            Some(riding) if riding.vehicle_id == mount.id => {
                riding.seatings = mount.seatings;
                let moved = riding.teleports != mount.teleports;
                riding.teleports = mount.teleports;
                let motion = riding.motions != mount.motions;
                riding.motions = mount.motions;
                match &mut riding.kind {
                    RideKind::Boat(boat) => {
                        if motion {
                            boat.velocity = mount.velocity;
                        }
                        if moved && too_far(boat.position, mount.position) {
                            boat.glide = Glide::NONE;
                            boat.position = mount.position;
                            boat.yaw = mount.yaw;
                            riding.answer_teleport = true;
                        } else if moved {
                            boat.glide =
                                Glide::new(mount.position, TELEPORT_STEPS).turning(mount.yaw);
                        }
                        boat.set_seat(boat_seat(mount.name, mount.index, mount.count));
                        steered
                    }
                    RideKind::Mount(ride) => match drive {
                        Some(drive) if drive.kind == ride.mount.kind => {
                            if motion {
                                ride.mount.velocity = mount.velocity;
                            }
                            if moved && too_far(ride.mount.position, mount.position) {
                                ride.mount.glide = Glide::NONE;
                                ride.mount.position = mount.position;
                                ride.mount.yaw = mount.yaw;
                                riding.answer_teleport = true;
                            } else if moved {
                                ride.mount.glide =
                                    Glide::new(mount.position, TELEPORT_STEPS).turning(mount.yaw);
                            }
                            ride.follow(&drive);
                            true
                        }
                        _ => false,
                    },
                    RideKind::Passive(ride) => {
                        ride.follow(&mount);
                        !steered && drive.is_none()
                    }
                }
            }
            _ => false,
        };
        if !kept {
            let waiting = self
                .waiting
                .iter()
                .position(|waiting| waiting.id == mount.id)
                .map(|at| self.waiting.swap_remove(at));
            let kind = if steered {
                let mut ride = match &waiting {
                    Some(waiting) => waiting.boat(),
                    None => Boat::new(mount.position, mount.yaw),
                };
                ride.set_seat(boat_seat(mount.name, mount.index, mount.count));
                RideKind::Boat(Box::new(ride))
            } else if let Some(drive) = drive {
                RideKind::Mount(Box::new(MountRide::new(
                    &mount,
                    &drive,
                    waiting.as_ref(),
                    self.last_keys,
                )))
            } else {
                RideKind::Passive(Box::new(PassiveRide::new(&mount, waiting.as_ref())))
            };
            self.riding = Some(Riding {
                vehicle_id: mount.id,
                kind,
                motions: mount.motions,
                teleports: mount.teleports,
                seatings: mount.seatings,
                answer_teleport: false,
                adrift: false,
            });
        }
        // Getting on turns the rider the way the client shows a boat, or a horse one tick before
        // (`1.21.11-mount-turning`): a mount that is still turning is not where the server says.
        if boat && boarding {
            self.player.yaw = mount.shown.map_or(mount.yaw, |shown| shown.yaw);
        } else if (boarding || seated_again) && is_horse_family(mount.name) {
            let shown = mount.shown;
            self.player.yaw = shown.map_or(mount.head_yaw, |shown| shown.prev_head_yaw);
            let pitch = shown.map_or(mount.pitch, |shown| shown.prev_pitch);
            self.player.pitch = (pitch % 360.0).clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES);
        }
    }

    /// Set Passengers: the server took the player off the vehicle. Handled at once, as a
    /// position often follows in the same frame.
    pub fn passengers_changed(&mut self, vehicle: i32, passengers: &[i32]) {
        if vehicle == self.entity_id {
            self.riders.clear();
            self.riders.extend_from_slice(passengers);
        }
        if self.vehicle_id() == Some(vehicle) && !passengers.contains(&self.entity_id) {
            self.riding = None;
        }
    }

    /// Who sits on the player.
    pub fn riders(&self) -> &[i32] {
        &self.riders
    }

    /// The world was emptied: none of its entities is left to have an age or a way to go.
    pub fn world_emptied(&mut self) {
        self.riders.clear();
        self.spawned.clear();
        self.others.clear();
    }

    /// Remove Entities: a removed vehicle drops its rider.
    pub fn entities_removed(&mut self, ids: &[i32]) {
        self.removed |= ids.contains(&self.entity_id);
        for id in ids {
            self.spawned.remove(id);
        }
        self.riders.retain(|rider| !ids.contains(rider));
        if self.vehicle_id().is_some_and(|id| ids.contains(&id)) {
            self.riding = None;
        }
    }

    /// The boat the player steers: entity id, feet and yaw, for the entity store.
    pub fn controlled_vehicle(&self) -> Option<(i32, [f64; 3], f32)> {
        match &self.riding {
            Some(Riding {
                vehicle_id,
                kind: RideKind::Boat(boat),
                ..
            }) => Some((*vehicle_id, boat.position, boat.yaw)),
            Some(Riding {
                vehicle_id,
                kind: RideKind::Mount(ride),
                ..
            }) => Some((*vehicle_id, ride.mount.position, ride.mount.yaw)),
            _ => None,
        }
    }

    /// Why the mob the player sits on is not steered, for logs: its saddle, attribute ids and
    /// the attribute ids this client resolved.
    pub fn mount_report(&self, world: &World) -> Option<String> {
        let entity = world.entities.get(self.vehicle_id()?)?;
        let mut equipment: Vec<_> = entity
            .equipment
            .iter()
            .map(|(slot, item)| (*slot, item.is_empty()))
            .collect();
        equipment.sort_unstable();
        let mut attributes: Vec<_> = entity.attributes.keys().copied().collect();
        attributes.sort_unstable();
        Some(format!(
            "equipment (slot, empty) {equipment:?}, attributes {attributes:?}, resolved ids {:?}, held {}",
            self.dig_data.mount_attributes, self.held.item_id
        ))
    }

    /// Names for entity types (id order) used to recognise the vehicle when the world has none.
    pub fn set_entity_names(&mut self, names: Vec<String>) {
        self.entity_names = names;
    }

    /// The state of the boat or mob the player steers, for the logs of a ride.
    pub fn ride_report(&self) -> Option<String> {
        match &self.riding.as_ref()?.kind {
            RideKind::Boat(boat) => Some(boat.report()),
            RideKind::Mount(ride) => Some(ride.mount.report()),
            RideKind::Passive(_) => None,
        }
    }

    /// Asks the server for the inventory of what the player rides.
    pub fn ask_vehicle_inventory(&self) -> PlayerCommand {
        PlayerCommand {
            entity_id: self.entity_id,
            action: COMMAND_OPEN_INVENTORY,
            jump_boost: 0,
        }
    }

    /// How far the third-person camera stands from the eye in the open: the camera distance times
    /// the scale of the player or of the mob they ride, whichever is more. A boat has neither
    /// (`1.21.11-camera-distance`). A `watched` entity is seen from its own distance (Minecraft
    /// Wiki, page "Attribute").
    pub fn camera_distance(&self, world: &World, watched: Option<i32>) -> f64 {
        let distance_of = |id| self.distance_behind(world, world.entities.get(id)?);
        if let Some(watched) = watched.and_then(distance_of) {
            return watched;
        }
        let own = self.player.attributes.camera_distance * self.player.attributes.scale;
        let mount = self.vehicle_id().and_then(distance_of);
        mount.map_or(own, |mount| own.max(mount))
    }

    /// The camera distance of a living entity times its scale.
    fn distance_behind(&self, world: &World, entity: &mako_world_v774::Entity) -> Option<f64> {
        let name = vehicle_name(world, &self.entity_names, entity.kind)?;
        if !sizes::is_living(name) {
            return None;
        }
        let value = |id: Option<i32>, attribute: &str, default: f64| {
            id.and_then(|id| entity.attributes.get(&id))
                .map_or(default, |sent| attribute_value(attribute, sent))
        };
        let data = &self.dig_data;
        let distance = value(
            data.camera_distance_attribute,
            "camera_distance",
            crate::v774_view::default_distance(name),
        );
        Some(distance * value(data.scale_attribute, "scale", 1.0))
    }

    /// The entity id of the vehicle the player sits on, if any.
    pub fn vehicle_id(&self) -> Option<i32> {
        self.riding.as_ref().map(|riding| riding.vehicle_id)
    }

    /// How the mount moves that the player steers, in blocks a tick.
    pub fn steered_motion(&self) -> Option<[f64; 3]> {
        match &self.riding.as_ref()?.kind {
            RideKind::Mount(ride) => Some(ride.mount.velocity),
            _ => None,
        }
    }

    /// The fill (0 to 1) of the jump bar and whether the mount is resting from a dash, while
    /// the player steers a horse or a camel (the bar replaces the experience bar); `None` for
    /// any other ride.
    pub fn jump_bar(&self) -> Option<(f32, bool)> {
        match &self.riding {
            Some(Riding {
                kind: RideKind::Mount(ride),
                ..
            }) if ride.mount.kind.jumps() => {
                Some((ride.charge.scale(), ride.mount.dash_cooldown > 0))
            }
            _ => None,
        }
    }

    /// The health and the most health of the living vehicle the player sits on, which the HUD
    /// draws as hearts in place of the food bar. `None` when the server sent no health.
    pub fn mount_health(&self, world: &World) -> Option<(f32, f32)> {
        let entity = world.entities.get(self.vehicle_id()?)?;
        let Some(EntityDataValue::Float(health)) = entity.metadata.get(&LIVING_HEALTH) else {
            return None;
        };
        let sent = self.dig_data.mount_attributes[3]
            .and_then(|id| entity.attributes.get(&id))
            .map(|health| attribute_value("max_health", health) as f32);
        let max = sent.or_else(|| {
            let name = world.registries.entity_type_name(entity.kind)?;
            mako_physics_v774::default_stats(name).map(|(_, health)| health)
        })?;
        Some((*health, max))
    }

    #[cfg(test)]
    fn is_riding(&self) -> bool {
        self.riding.is_some()
    }

    /// Move Vehicle from the server: it puts the steered vehicle where it says (unless it is
    /// there already) and the client answers with what it has, either way.
    pub fn vehicle_moved(&mut self, packet: &VehicleMove, out: &mut Vec<Outgoing>) {
        let far = |at: [f64; 3]| {
            let square: f64 = at
                .iter()
                .zip(packet.position)
                .map(|(old, new)| (old - new) * (old - new))
                .sum();
            square.sqrt() > 1e-5
        };
        let (yaw, pitch) = (packet.yaw % 360.0, packet.pitch.clamp(-90.0, 90.0));
        match self.riding.as_mut().map(|riding| &mut riding.kind) {
            Some(RideKind::Mount(ride)) => {
                let mount = &mut ride.mount;
                if far(mount.glide.reported(mount.position)) {
                    mount.glide = Glide::NONE;
                    mount.position = packet.position;
                    mount.yaw = yaw;
                    mount.pitch = pitch;
                }
                out.push(Outgoing::MoveVehicle(mount.move_packet()));
            }
            Some(RideKind::Boat(boat)) => {
                if far(boat.glide.reported(boat.position)) {
                    boat.glide = Glide::NONE;
                    boat.position = packet.position;
                    boat.yaw = yaw;
                    boat.pitch = pitch;
                }
                out.push(Outgoing::MoveVehicle(boat.move_packet()));
            }
            _ => {}
        }
    }

    pub fn new() -> Self {
        Self {
            charts: (false, false),
            tick_times_asked: false,
            portal: [0.0; 2],
            portal_began: false,
            nausea: [0.0; 2],
            sight: SightState::default(),
            turn: [0.0; 2],
            screen_ticks: 0,
            first_person: true,
            others: Motions::default(),
            flying: flying::Flying::default(),
            entity_id: -1,
            uuid: 0,
            listed_spectator: false,
            player: Player::new(0.0, 0.0, 0.0, 0.0, 0.0),
            previous: [0.0; 3],
            positioned: false,
            in_world: false,
            removed: false,
            own_teleport: OwnTeleport::NONE,
            vanished: None,
            skips_tick: false,
            clock: TickClock::default(),
            interactor: Interactor::new(),
            interaction_scratch: Vec::new(),
            raycast_scratch: RefCell::new(Vec::new()),
            clicks: Clicks::default(),
            attack_held: false,
            suppress_dig_continue: false,
            miss_delay: 0,
            item_user: ItemUser::new(),
            use_down: false,
            attack_toggles: false,
            use_toggles: false,
            held_use: HeldUse::default(),
            held_attack: HeldAttack::default(),
            sent_slot: 0,
            named_slot: 0,
            hud_ticks: 0,
            held: Slot::empty(),
            dig_tool: Slot::empty(),
            last_held: Slot::empty().item_id,
            spent: Vec::new(),
            using_id: Slot::empty().item_id,
            offhand: Slot::empty(),
            offhand_use: HeldUse::default(),
            remainders: [Slot::empty(), Slot::empty()],
            screen: Screen::default(),
            broken_now: None,
            crit_blow: None,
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
            stuck: [0; 2],
            effect_marks: Default::default(),
            air: MAX_AIR_SUPPLY,
            eyes_in_water: false,
            status: BTreeMap::new(),
            attribute_bases: BTreeMap::new(),
            pushers: Vec::new(),
            pushing: Vec::new(),
            spin_targets: Vec::new(),
            rockets: 0,
            in_rain: false,
            vehicle_boxes: Vec::new(),
            border: WorldBorder::default(),
            kept_out: false,
            last_keys: RiderKeys::default(),
            riding: None,
            riders: Vec::new(),
            aboard: Vec::new(),
            entity_names: Vec::new(),
            waiting: Vec::new(),
            on_fire: false,
            glowing: false,
            bed: None,
            sleep_ticks: 0,
            dead_ticks: 0,
            score: 0,
            view_bob: ViewBob::default(),
            fov: [1.0; 2],
            fov_effects: 1.0,
            no_sprint_fov: false,
            no_effects_fov: false,
            speed_without_effects: None,
            #[cfg(feature = "dev")]
            shot_partial: None,
            hand_motion: HandMotion::default(),
            hands_busy: false,
            steps: StepTracker::new(),
            motion_scratch: Vec::new(),
            motion_sounds: Vec::new(),
            eat_crumbs: Vec::new(),
            brush_strokes: Vec::new(),
            click_sounds: Vec::new(),
            left_handed: false,
            tick_count: 0,
            world_ticks: 0,
            spawned: BTreeMap::new(),
            loading: false,
            view: None,
            placed: Cell::new(None),
            tool_use: None,
            operator: false,
            command_target: None,
            placed_plan: RefCell::new(Vec::new()),
            clicked: RefCell::default(),
            predicted_placements: Vec::new(),
            block_predictions: BlockPredictions::default(),
            predicted_cells: Default::default(),
            broken: Vec::new(),
        }
    }

    pub fn join(&mut self, entity_id: i32, game_mode: i8, hardcore: bool) {
        self.leave_world();
        self.entity_id = entity_id;
        self.set_game_mode(game_mode);
        self.in_world = true;
        // Where the real client's player stands until the server places it
        // (`join_late_position`); the last sent look stays 0.
        self.player.yaw = START_YAW;
        self.hardcore = hardcore;
    }

    /// The server took the player out of the world. Like a player that never joined one, it does
    /// nothing until the next Join Game, and nothing of the old world is left on it.
    pub fn leave_world(&mut self) {
        let dig_data = self.dig_data.clone();
        let entity_names = std::mem::take(&mut self.entity_names);
        *self = Self::new();
        self.dig_data = dig_data;
        self.entity_names = entity_names;
    }

    /// The dimension type's `ultrawarm` flag (Join Game, Respawn): flowing lava pushes harder.
    pub fn set_ultrawarm(&mut self, ultrawarm: bool) {
        self.player.ultrawarm = ultrawarm;
    }

    /// A Join Game packet. One that comes while the player is in a world, without a configuration
    /// between them, keeps the slot (which the server is told again), the hunger, the experience,
    /// the effects and what the last movement packets said (`state_rejoin` in
    /// `scenarios/1.21.11-network`).
    pub fn log_in(&mut self, entity_id: i32, game_mode: i8, hardcore: bool) {
        let kept = self.in_world.then(|| {
            (
                self.selected_slot(),
                self.vitals,
                (self.xp_progress, self.xp_level),
                std::mem::take(&mut self.status),
                self.player.sent,
            )
        });
        self.join(entity_id, game_mode, hardcore);
        let Some((slot, vitals, experience, status, sent)) = kept else {
            return;
        };
        self.apply_held_slot(i32::from(slot));
        self.vitals.food = vitals.food;
        self.vitals.saturation = vitals.saturation;
        (self.xp_progress, self.xp_level) = experience;
        for (id, effect) in &status {
            if let Some(slot) = self.effect_slot(*id) {
                *slot = effect.amplifier as u16 + 1;
            }
        }
        self.status = status;
        self.player.sent = sent;
    }

    /// Join Game has come and the player ticks, placed by the server or not.
    pub fn in_world(&self) -> bool {
        self.in_world
    }

    /// After a Respawn that keeps no entity data the real client looks for room: it goes up from
    /// height 0 block by block until its player touches nothing (`respawn_late_teleport`).
    pub fn rise_from_blocks(&mut self, world: &impl CollisionWorld, top: i32) {
        for y in 0..top {
            self.player.position[1] = f64::from(y);
            if !has_collision(&self.player.aabb(), world) {
                break;
            }
        }
        self.previous = self.player.position;
    }

    /// The loading terrain screen opens (Join Game, Respawn). The real 1.21.11 client sends only
    /// Client Tick End each tick until the screen closes (`1.21.11-dimension` traces `to_end`,
    /// `to_nether`, `death`): no input, no movement, no position reminder.
    pub fn begin_loading(&mut self) {
        self.clicks = Clicks::default();
        self.loading = true;
    }

    /// The loading screen closed: Player Loaded goes out, ahead of the tick's other packets.
    pub fn finish_loading(&mut self, out: &mut Vec<Outgoing>) {
        if self.loading {
            self.loading = false;
            out.push(Outgoing::PlayerLoaded(PlayerLoaded));
        }
    }

    /// The player's velocity, for traces.
    pub fn velocity(&self) -> [f64; 3] {
        self.player.velocity
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /// A Respawn packet: a new player in the new dimension. `kept` is the packet's data-kept mask
    /// (protocol wiki, Respawn): bit 0 keeps the attributes, bit 1 keeps the entity data. What a
    /// bit does not keep starts over, as `join` does, except that attribute base values always
    /// survive (recorded: `respawn_keep` in `traces/1.21.11-server-play/loading.json`). Bits above
    /// those two mean nothing.
    pub fn respawn(&mut self, entity_id: i32, game_mode: i8, hardcore: bool, kept: u8) {
        let attributes = (kept & KEEP_ATTRIBUTES != 0).then_some({
            (
                self.player.attributes,
                self.armor,
                self.max_health,
                self.dig_state.block_break_speed,
                self.dig_state.mining_efficiency,
                self.dig_state.submerged_mining_speed,
            )
        });
        let data = (kept & KEEP_METADATA != 0).then_some({
            (
                (self.player.yaw, self.player.pitch, self.player.velocity),
                self.vitals.health,
                self.absorption,
                self.air,
                self.player.ticks_frozen,
                self.on_fire,
                self.stuck,
                std::mem::take(&mut self.effect_marks),
                self.glowing,
                self.player.fall_flying,
                // The pose and the sprint go on, and what the server knows about them
                // (`01_` to `03_` in `1.21.11-held-keys-dimension`).
                (
                    self.player.pose,
                    self.player.sprinting,
                    self.player.sprint_speed,
                ),
                (self.player.sent.inputs, self.sent_sprinting),
            )
        });
        let interactor = self.interactor.after_respawn();
        let hand_motion = std::mem::take(&mut self.hand_motion);
        let bases = std::mem::take(&mut self.attribute_bases);
        let world_ticks = self.world_ticks;
        let spawned = std::mem::take(&mut self.spawned);
        let others = std::mem::take(&mut self.others);
        let sent_slot = self.sent_slot;
        let (uuid, listed_spectator) = (self.uuid, self.listed_spectator);
        self.join(entity_id, game_mode, hardcore);
        self.uuid = uuid;
        self.listed_spectator = listed_spectator;
        // The new player starts on the first slot, and the server is told when it knows another one.
        self.sent_slot = sent_slot;
        self.world_ticks = world_ticks;
        self.spawned = spawned;
        self.others = others;
        self.interactor = interactor;
        self.hand_motion = hand_motion;
        self.hand_motion.new_player();
        // The loading screen lets go of the attack key like any other (`04_attack_key` in
        // `1.21.11-held-keys-dimension`, `112_attack_key_immediate_respawn`).
        self.miss_delay = keys::UNTIL_RELEASED;
        self.apply_attributes(&UpdateAttributes {
            entity_id,
            attributes: bases
                .into_iter()
                .map(|(id, base)| EntityAttribute {
                    id,
                    base,
                    modifiers: Vec::new(),
                })
                .collect(),
        });
        if let Some((attributes, armor, max_health, break_speed, efficiency, submerged)) =
            attributes
        {
            self.player.attributes = attributes;
            self.armor = armor;
            self.max_health = max_health;
            self.dig_state.block_break_speed = break_speed;
            self.dig_state.mining_efficiency = efficiency;
            self.dig_state.submerged_mining_speed = submerged;
        }
        if let Some((
            look,
            health,
            absorption,
            air,
            frozen_ticks,
            on_fire,
            stuck,
            effect_marks,
            glowing,
            fall_flying,
            moves,
            told,
        )) = data
        {
            (self.player.yaw, self.player.pitch, self.player.velocity) = look;
            self.vitals.health = health;
            self.absorption = absorption;
            self.air = air;
            self.player.ticks_frozen = frozen_ticks;
            self.on_fire = on_fire;
            self.stuck = stuck;
            self.effect_marks = effect_marks;
            self.glowing = glowing;
            self.player.fall_flying = fall_flying;
            (
                self.player.pose,
                self.player.sprinting,
                self.player.sprint_speed,
            ) = moves;
            (self.player.sent.inputs, self.sent_sprinting) = told;
        }
    }

    /// The Respawn led into another dimension.
    pub fn enter_dimension(&mut self) {
        self.interactor.restart_sequence();
    }

    /// The shot harness's hosted world is never hardcore; its hardcore scenarios turn it on.
    #[cfg(feature = "dev")]
    pub fn set_hardcore(&mut self, hardcore: bool) {
        self.hardcore = hardcore;
    }

    pub fn entity_id(&self) -> i32 {
        self.entity_id
    }

    pub fn is_positioned(&self) -> bool {
        self.positioned
    }

    /// Replaces the interaction state, for tests that continue a recorded sequence counter.
    #[doc(hidden)]
    pub fn replace_interactor(&mut self, interactor: Interactor) {
        self.interactor = interactor;
    }

    /// Whether the client is holding an item use such as eating or blocking.
    #[doc(hidden)]
    pub fn using_item(&self) -> bool {
        self.item_user.is_using()
    }

    #[doc(hidden)]
    pub fn item_user(&self) -> &ItemUser {
        &self.item_user
    }

    #[doc(hidden)]
    pub fn interactor(&self) -> &Interactor {
        &self.interactor
    }

    #[cfg(test)]
    fn player(&self) -> &Player {
        &self.player
    }

    #[doc(hidden)]
    pub fn physics(&self) -> &Player {
        &self.player
    }

    #[doc(hidden)]
    pub fn replace_physics(&mut self, player: Player) {
        self.previous = player.position;
        self.player = player;
        self.positioned = true;
    }

    #[doc(hidden)]
    pub fn set_report_data(
        &mut self,
        items: &ItemRegistry,
        attributes: ReportNames,
        effects: ReportNames,
    ) {
        self.dig_data = Arc::new(DigData::new(items, attributes, effects));
    }

    #[doc(hidden)]
    pub fn immediate_break_target(&self, world: &impl CollisionWorld) -> Option<BlockPos> {
        let hit = self.crosshair_hit(world)?;
        let speed = self.dig_speed(world, Some(&hit));
        let breaks = if self.player.abilities.instabuild {
            self.creative_can_break(world)
        } else {
            speed >= 1.0
        };
        breaks.then_some(BlockPos {
            x: hit.pos[0],
            y: hit.pos[1],
            z: hit.pos[2],
        })
    }

    #[doc(hidden)]
    pub fn dig_destroy_delay(&self) -> u8 {
        self.interactor.destroy_delay()
    }

    pub fn yaw(&self) -> f32 {
        self.player.yaw
    }

    pub fn pitch(&self) -> f32 {
        self.player.pitch
    }

    /// The ticks since `take_hud_ticks`, also those of a dead or loading player.
    pub fn ticks(&self) -> u32 {
        self.hud_ticks
    }

    pub(crate) fn ticks_and_clock(&self) -> (u64, u32) {
        (self.tick_count, self.clock.micros)
    }

    /// How far into the next tick the clock is, from 0 to 1.
    pub(crate) fn tick_fraction(&self) -> f32 {
        #[cfg(feature = "dev")]
        if let Some(partial) = self.shot_partial {
            return partial;
        }
        self.clock.partial()
    }

    /// Where the entity `id` stands, the player included; `None` for one the client does not know.
    pub fn feet_of(
        &self,
        id: i32,
        entities: &mako_world_v774::entities::EntityStore,
    ) -> Option<[f64; 3]> {
        if id == self.entity_id() {
            return Some(self.position());
        }
        entities.get(id).map(|entity| entity.position)
    }

    pub fn position(&self) -> [f64; 3] {
        self.player.position
    }

    /// The height of the player's box in the current pose.
    pub fn height(&self) -> f32 {
        self.player
            .pose
            .scaled_dimensions(self.player.attributes.scale as f32)
            .height
    }

    /// The server's item cooldowns and how far the frame is into the next tick.
    pub fn item_cooldowns(&self) -> (&ItemCooldowns, f32) {
        (&self.cooldowns, self.tick_fraction())
    }

    /// The feet this frame, between the last two ticks.
    pub fn feet(&self) -> [f64; 3] {
        let alpha = f64::from(self.tick_fraction());
        let lerp = |from: f64, to: f64| from + (to - from) * alpha;
        [
            lerp(self.previous[0], self.player.position[0]),
            lerp(self.previous[1], self.player.position[1]),
            lerp(self.previous[2], self.player.position[2]),
        ]
    }

    pub fn eye(&self) -> DVec3 {
        let alpha = f64::from(self.tick_fraction());
        let lerp = |from: f64, to: f64| from + (to - from) * alpha;
        DVec3::new(
            lerp(self.previous[0], self.player.position[0]),
            lerp(self.previous[1], self.player.position[1]) + f64::from(self.player.eye_height()),
            lerp(self.previous[2], self.player.position[2]),
        )
    }

    /// Where the camera sits: the eye with the eased camera height (see
    /// `Player::ease_camera_eye`), so it does not jump when the pose changes.
    pub fn camera_eye(&self) -> DVec3 {
        let alpha = self.tick_fraction();
        let eye = self.eye();
        let eased = self.player.camera_eye_height_at(alpha);
        DVec3::new(
            eye.x,
            eye.y - f64::from(self.player.eye_height()) + f64::from(eased),
            eye.z,
        )
    }

    /// Turns by whole degrees; the caller applies mouse sensitivity.
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.player.yaw += yaw;
        // Whole turns go first, then the ends: a jump by -12000 degrees from 89.7 leads to -30.3 and
        // not to -90 (`near_ends_0` in `1.21.11-mouse-look-more`).
        self.player.pitch =
            ((self.player.pitch + pitch) % 360.0).clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES);
        self.limit_look_on_boat();
    }

    /// A boat rider looks at most 105 degrees to either side, as soon as the mouse moves.
    fn limit_look_on_boat(&mut self) {
        if let Some(Riding { kind, .. }) = &self.riding {
            let boat_yaw = match kind {
                RideKind::Boat(boat) => Some(boat.yaw),
                RideKind::Passive(ride) => ride.boat_yaw(),
                RideKind::Mount(_) => None,
            };
            if let Some(yaw) = boat_yaw {
                self.player.yaw = clamp_to_boat(self.player.yaw, yaw);
            }
        }
    }

    pub fn sprinting(&self) -> bool {
        self.player.sprinting
    }

    pub fn crouching(&self) -> bool {
        self.player.crouching
    }

    pub fn kicks_up_dust(&self) -> bool {
        self.player.kicks_up_dust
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

    pub fn sleeping(&self) -> bool {
        self.bed.is_some()
    }

    /// The alpha, out of 255, of the dark sheet over a sleeper's picture (up to 220).
    pub fn sleep_darkness(&self) -> u8 {
        let ticks = u16::from(self.sleep_ticks);
        let share = if ticks <= 100 {
            ticks
        } else {
            110u16.saturating_sub(ticks) * 10
        };
        (share * 220 / 100).min(220) as u8
    }

    fn sleep_tick(&mut self) {
        if self.bed.is_some() {
            self.sleep_ticks = (self.sleep_ticks + 1).min(100);
        } else if self.sleep_ticks > 0 {
            self.sleep_ticks = self.sleep_ticks.max(100) + 1;
            if self.sleep_ticks >= 110 {
                self.sleep_ticks = 0;
            }
        }
    }

    pub fn score(&self) -> i32 {
        self.score
    }

    /// The command that gets a sleeping player up.
    pub fn leave_bed(&self) -> Option<Outgoing> {
        self.bed.map(|_| {
            Outgoing::PlayerCommand(PlayerCommand {
                entity_id: self.entity_id,
                action: COMMAND_LEAVE_BED,
                jump_boost: 0,
            })
        })
    }

    fn lie_down(&mut self, bed: Option<[i32; 3]>) {
        self.bed = bed;
        match bed {
            Some(bed) => self.player.lie_down(bed),
            None => self.player.get_up(),
        }
    }

    pub fn apply_position(&mut self, sync: &SyncPosition, out: &mut Vec<Outgoing>) {
        // The confirmation goes first, then the echo of the new place (the session leaves
        // both to us, see `PlaySession::reply_from_caller`).
        out.push(Outgoing::ConfirmTeleport(ConfirmTeleport {
            teleport_id: sync.teleport_id,
        }));
        // A rider stays on the seat and only says where that is.
        if self.riding.is_none() {
            self.player.apply_sync_position(sync);
            self.previous = self.player.position;
        }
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
        let pitch = if rotation.relative_pitch {
            self.player.pitch + rotation.pitch
        } else {
            rotation.pitch
        };
        self.player.pitch = pitch.clamp(-90.0, 90.0);
    }

    /// The server turns the view to a place or an entity (`/rotate ... facing`, `/tp ... facing`).
    ///
    /// The look goes from the own feet or eyes, as the packet says, to the place. An entity the
    /// client knows is where the client shows it, not where the packet says (`moving_target` in
    /// `1.21.11-look-at`). The arc tangent is the game's approximation: 89.99999 degrees up.
    pub fn look_at(&mut self, look: &PlayerLookAt, world: &World) {
        // 180 by pi, both in single precision: in double precision the last bits differ.
        const DEGREES: f64 = (180.0 / std::f32::consts::PI) as f64;
        let eyes = |anchor, height: f64| {
            if anchor == LookAtAnchor::Eyes {
                height
            } else {
                0.0
            }
        };
        let own_eyes = f64::from(self.player.eye_height());
        let target = look.entity.and_then(|to| {
            if to.entity_id == self.entity_id {
                let [x, y, z] = self.player.position;
                return Some([x, y + eyes(to.anchor, own_eyes), z]);
            }
            let entity = world.entities.get(to.entity_id)?;
            let name = world.registries.entity_type_name(entity.kind)?;
            let [x, y, z] = self.place_of(entity);
            let height = crate::v774_spectator_view::eye_height(name, entity);
            Some([x, y + eyes(to.anchor, height), z])
        });
        let to = target.unwrap_or(look.position);
        let [x, y, z] = self.player.position;
        let from = [x, y + eyes(look.anchor, own_eyes), z];
        let [dx, dy, dz] = [0, 1, 2].map(|axis| to[axis] - from[axis]);
        let level = (dx * dx + dz * dz).sqrt();
        // A level look has the pitch 0 and not -0.
        let pitch = 0.0 - (mako_physics::atan2(dy, level) * DEGREES) as f32;
        let yaw = (mako_physics::atan2(dz, dx) * DEGREES) as f32 - 90.0;
        let (yaw, pitch) = (wrap_degrees(yaw), wrap_degrees(pitch));
        if yaw.is_finite() && pitch.is_finite() {
            self.player.yaw = yaw;
            self.player.pitch = pitch.clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES);
        }
    }

    /// The game mode says what the player may do until an abilities packet says it: a death sends
    /// that packet before the Respawn and none after it (`31_immediate_creative` and
    /// `50_respawn_creative` in `1.21.11-screens-closed`).
    fn set_game_mode(&mut self, mode: i8) {
        self.game_mode = mode;
        let abilities = &mut self.player.abilities;
        let (creative, spectator) = (mode == GAME_MODE_CREATIVE, mode == GAME_MODE_SPECTATOR);
        abilities.invulnerable = creative || spectator;
        abilities.may_fly = creative || spectator;
        abilities.instabuild = creative;
        abilities.flying = spectator || creative && abilities.flying;
    }

    pub fn apply_abilities(&mut self, flags: i8, flying_speed: f32, walking_speed: f32) {
        let abilities = &mut self.player.abilities;
        abilities.invulnerable = flags & ABILITY_INVULNERABLE != 0;
        abilities.may_fly = flags & ABILITY_MAY_FLY != 0;
        abilities.instabuild = flags & ABILITY_INSTABUILD != 0;
        // A server can make a player fly who may not (`speeds` in `1.21.11-network`).
        abilities.flying = flags & ABILITY_FLYING != 0;
        abilities.flying_speed = flying_speed;
        abilities.walking_speed = walking_speed;
    }

    /// The wheel in spectator mode, positive away from the user. Nothing is sent; the next
    /// abilities packet of the server replaces the speed.
    pub fn scroll_flying_speed(&mut self, notches: i32) {
        let speed = &mut self.player.abilities.flying_speed;
        *speed = scrolled_flying_speed(*speed, notches);
    }

    pub fn apply_velocity(&mut self, entity_id: i32, velocity: [f64; 3]) {
        if entity_id == self.entity_id {
            self.player.velocity = velocity;
        }
    }

    /// An explosion near the player: its knockback is added to the player's motion
    /// (`1.21.11-explode`, the Explode packet's player knockback).
    pub fn apply_explosion(&mut self, knockback: Option<[f64; 3]>) {
        if let Some(push) = knockback {
            for (velocity, add) in self.player.velocity.iter_mut().zip(push) {
                *velocity += add;
            }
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
            // A dig and an item in use wait behind the death screen, as behind any other; without
            // that screen the next tick ends them (`109_` to `116_` in `1.21.11-held-keys`).
            self.clicks = Clicks::default();
            self.attack_held = false;
            self.suppress_dig_continue = false;
            self.use_down = false;
        }
        self.dead = dead;
        self.player.dead = dead;
    }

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

    /// An anvil's result costs its levels at once, before the server answers
    /// (`1.21.11-menu-results`, `ac_anvil_last_levels`).
    pub fn keep_xp_level(&mut self, level: i32) {
        self.xp_level = level.max(0);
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

    /// The swing of the cape in step with the walk, in degrees.
    pub fn cape_step(&self) -> f32 {
        self.view_bob.cape_swing(self.tick_fraction())
    }

    /// The view bob for this frame, before the View Bobbing option applies.
    pub fn bobbing(&self) -> Bobbing {
        self.view_bob.sample(self.tick_fraction())
    }

    /// The screenshot harness draws a frame with the real client's partial tick.
    #[cfg(feature = "dev")]
    pub fn set_shot_partial(&mut self, partial: Option<f32>) {
        self.shot_partial = partial;
    }

    /// Puts the walk phase and bob amount of a real recording in (the shot harness presses no keys).
    pub fn set_view_bob(&mut self, walked_o: f32, walked: f32, amount_o: f32, amount: f32) {
        self.view_bob = ViewBob::from_ticks(walked_o, walked, amount_o, amount);
    }

    /// The first-person hand for this frame: equip height, sway and the item that is drawn.
    pub fn hand_frame(&self) -> HandFrame<'_> {
        self.hand_motion
            .main_frame(self.tick_fraction(), self.player.yaw, self.player.pitch)
    }

    /// How both hands move.
    pub fn set_hand_swap(&mut self, swap: Option<crate::hand::SwapStyle>) {
        self.hand_motion.set_swap(swap);
    }

    pub fn hand_motion(&self) -> &HandMotion {
        &self.hand_motion
    }

    /// The off hand for this frame.
    pub fn off_hand_frame(&self) -> HandFrame<'_> {
        self.hand_motion.off_frame(self.tick_fraction())
    }

    /// How far a drawn bow narrows the field of view: 1 at no draw, 0.85 at a full draw (20
    /// ticks), with the square of the draw time in between. Measured on the real client's
    /// frames (`1.21.11-shots-use` `bowd`): the picture scales by 1.024, 1.040, 1.087, 1.156 and
    /// 1.216 at 7, 9, 13, 17 and 21 ticks of draw.
    fn bow_fov_scale(&self) -> f32 {
        if !self.item_user.is_using() || !matches!(self.active_use().action, UseAction::Bow) {
            return 1.0;
        }
        let progress = (self.item_user.use_ticks() as f32 / 20.0).min(1.0);
        1.0 - 0.15 * progress * progress
    }

    /// The field of view moves half the way to its target each tick, from what the tick
    /// started with, and stays between 0.1 and 1.5. The target is the mean of 1 and the
    /// ground speed over the walking speed, a tenth more while flying, narrowed by a drawn
    /// bow, and scaled towards 1 by the FOV Effects option (real client, `1.21.11-fov`).
    fn tick_fov(&mut self) {
        let walking = f64::from(self.player.abilities.walking_speed);
        let mut target = 1.0;
        if walking > 0.0 {
            let sprint = if self.player.sprint_speed && !self.no_sprint_fov {
                1.0 + mako_physics_v774::SPRINT_SPEED_MODIFIER
            } else {
                1.0
            };
            let unboosted = self.speed_without_effects.filter(|_| self.no_effects_fov);
            let speed = unboosted.unwrap_or(self.player.attributes.movement_speed) * sprint;
            target = ((speed / walking + 1.0) / 2.0) as f32;
        }
        if self.flying() {
            target *= 1.1;
        }
        target *= self.bow_fov_scale();
        target = 1.0 + (target - 1.0) * self.fov_effects;
        // A spyglass shows a tenth of the field of view, whatever else changes it.
        if self.first_person && self.scoping() {
            target = 0.1;
        }
        self.fov[0] = self.fov[1];
        self.fov[1] = (self.fov[1] + (target - self.fov[1]) * 0.5).clamp(0.1, 1.5);
    }

    /// What the view narrows to with the camera under water or in lava (`1.21.11-vision-media`): 6/7 (FOV 70 draws as 60), blended
    /// by FOV Effects (real frames at 0.5 and 1, `1.21.11-shots-underfov`).
    pub fn water_fov_scale(&self) -> f32 {
        1.0 - self.fov_effects / 7.0
    }

    /// The Sprint Window option, in ticks; 0 turns the double tap off.
    pub fn set_sprint_window(&mut self, ticks: u8) {
        self.player.sprint_window = ticks;
    }

    /// The FOV Effects option, from 0 to 1.
    pub fn set_fov_effects(&mut self, scale: f32) {
        self.fov_effects = scale;
    }

    /// The FOV Changer mod: the view does not widen while sprinting or with speed effects. Only the
    /// picture changes.
    pub fn set_fov_mods(&mut self, no_sprint: bool, no_effects: bool) {
        self.no_sprint_fov = no_sprint;
        self.no_effects_fov = no_effects;
    }

    /// The texture ids of the pictures the worn armour draws over the view (a carved pumpkin's
    /// blur, or any `equippable` camera overlay), bottom one first: feet up to head.
    pub fn camera_overlays<'a>(&'a self, world: &'a World) -> [Option<&'a str>; 4] {
        std::array::from_fn(|from_feet| {
            // Menu slots 5 to 8 are head, chest, legs, feet.
            let menu = 8 - from_feet;
            let stack = world.inventory.player_slots.get(menu)?;
            let worn = self.dig_data.worn(stack, &world.registries)?;
            let here = worn.on().and_then(WornOn::menu_slot) == Some(menu);
            worn.camera_overlay().filter(|_| here)
        })
    }

    pub fn set_first_person(&mut self, first_person: bool) {
        self.first_person = first_person;
    }

    /// Looking through a spyglass.
    pub fn scoping(&self) -> bool {
        self.item_user.is_using() && self.active_use().spyglass
    }

    /// The hand an item is in use in (`true`: the off hand), for the player's own model.
    pub fn use_hand(&self) -> Option<bool> {
        self.item_user.is_using().then_some(self.using_offhand)
    }

    pub fn effect_marks(&self) -> EffectMarks<'_> {
        let (particles, ambient, invisible) = &self.effect_marks;
        EffectMarks {
            particles,
            ambient: *ambient,
            invisible: *invisible,
        }
    }

    /// The arrows and the bee stings in the player's body.
    pub fn stuck(&self) -> [i32; 2] {
        self.stuck
    }

    /// The portal and nausea strengths and the turning of the distortion (Minecraft Wiki,
    /// Nausea and Nether portal; real client, `1.21.11-shots-overlay-measure`).
    fn tick_distortion(&mut self, world: &impl CollisionWorld) {
        self.screen_ticks = self.screen_ticks.wrapping_add(1);
        let (strength, begins) = portal_step(self.portal[1], self.in_nether_portal(world));
        self.portal = [self.portal[1], strength];
        self.portal_began |= begins;
        let left = self
            .status_effects()
            .find_map(|(name, effect)| (name == "minecraft:nausea").then_some(effect.duration));
        self.nausea = match left {
            None => [0.0; 2],
            Some(left) => {
                let step = if left == EFFECT_INFINITE || left > NAUSEA_LAST_TICKS {
                    NAUSEA_GAIN
                } else {
                    -NAUSEA_FADE
                };
                [self.nausea[1], (self.nausea[1] + step).clamp(0.0, 1.0)]
            }
        };
        // Each distortion turns at its own speed, both together by the mean of the two
        // weighted by strength. The angle is kept when they end.
        let (portal, nausea) = (self.portal[1], self.nausea[1]);
        let both = portal + nausea;
        let speed = if both > 0.0 {
            (PORTAL_TURN * portal + NAUSEA_TURN * nausea) / both
        } else {
            0.0
        };
        let before = self.turn[1] % 360.0;
        self.turn = [before, before + speed];
    }

    /// Whether the player's box reaches into a nether portal's pane.
    fn in_nether_portal(&self, world: &impl CollisionWorld) -> bool {
        let Some(view) = world.dig_world() else {
            return false;
        };
        let feet = self.feet();
        let [x, y, z] = feet;
        let (lo, hi) = ([x - 0.3, y, z - 0.3], [x + 0.3, y + 1.8, z + 0.3]);
        let cells = |axis: usize| lo[axis].floor() as i32..=hi[axis].floor() as i32;
        cells(0).any(|bx| {
            cells(1).any(|by| {
                cells(2).any(|bz| {
                    view.world.block(bx, by, bz).is_some_and(|state| {
                        view.registry.block_name(state) == Some("minecraft:nether_portal")
                            // The pane is a quarter block thick, across the other axis.
                            && {
                                let across = if view.registry.property(state, "axis") == Some("z") {
                                    (0, bx)
                                } else {
                                    (2, bz)
                                };
                                let start = f64::from(across.1);
                                lo[across.0] < start + 0.625 && hi[across.0] > start + 0.375
                            }
                    })
                })
            })
        })
    }

    /// Whether a portal began to pull at the player since the last call.
    pub fn take_portal_began(&mut self) -> bool {
        std::mem::take(&mut self.portal_began)
    }

    /// The portal distortion this frame, 0 to 1.
    pub fn portal_intensity(&self) -> f32 {
        let [before, after] = self.portal;
        before + (after - before) * self.tick_fraction()
    }

    /// The nausea distortion this frame, 0 to 1.
    pub fn nausea_intensity(&self) -> f32 {
        let [before, after] = self.nausea;
        before + (after - before) * self.tick_fraction()
    }

    /// The angle of the distortion's turning axis this frame, degrees.
    pub fn distortion_angle(&self) -> f32 {
        let [before, after] = self.turn;
        before + (after - before) * self.tick_fraction()
    }

    /// The player's ticks with the part of this one, for what the screen moves by frame.
    pub fn screen_time(&self) -> f32 {
        self.screen_ticks as f32 + self.tick_fraction()
    }

    /// Ticks since the player appeared, which the portal texture animates by.
    pub fn screen_ticks(&self) -> u32 {
        self.screen_ticks
    }

    /// The field of view this frame as a multiple of the option.
    pub fn fov_scale(&self) -> f32 {
        let [before, after] = self.fov;
        before + (after - before) * self.tick_fraction()
    }

    /// The hand an item is in use in (`true`: the off hand) and what the use looks like in
    /// first person: a meal or a drink shakes and tucks in, a raised shield sits still. Other
    /// uses (a bow, a spyglass) have no pose of their own yet.
    pub fn hand_use(&self) -> Option<(bool, HandUse)> {
        // A riptide launch spins whatever both hands hold.
        if self.player.spin_attack {
            return Some((false, HandUse::Spin));
        }
        if !self.item_user.is_using() {
            return None;
        }
        let held = self.active_use();
        let drawn = self.item_user.use_ticks() as f32 + self.tick_fraction();
        let kind = match held.action {
            UseAction::Consume { .. } if held.consume_ticks > 0 => {
                let total = held.consume_ticks as f32;
                HandUse::Eat {
                    remaining: total - drawn + 1.0,
                    total,
                }
            }
            UseAction::Hold if held.block_delay.is_some() => HandUse::Block,
            UseAction::Hold => match held.tool {
                Some(HeldTool::Brush) => HandUse::Brush {
                    remaining: BRUSH_USE_TICKS - drawn + 1.0,
                },
                Some(HeldTool::Horn) => HandUse::Horn,
                Some(HeldTool::Bundle) => return None,
                None => HandUse::Spear(v774_item_use::spear_use(held.spear?, drawn)),
            },
            UseAction::Bow => HandUse::Bow { drawn },
            UseAction::Crossbow { .. } => HandUse::Crossbow {
                drawn,
                charge: held.charge_ticks as f32,
            },
            UseAction::Trident { .. } => HandUse::Trident { drawn },
            _ => return None,
        };
        Some((self.using_offhand, kind))
    }

    /// The item in use, as item definitions ask for it: whether it is in the off hand, for how many
    /// ticks, and how far a crossbow is drawn.
    pub fn item_in_use(&self) -> Option<(bool, u32, f32)> {
        if !self.item_user.is_using() {
            return None;
        }
        let ticks = self.item_user.use_ticks();
        let held = self.active_use();
        let pull = match held.action {
            UseAction::Crossbow { .. } => ticks as f32 / held.charge_ticks.max(1) as f32,
            _ => 0.0,
        };
        Some((self.using_offhand, ticks, pull.min(1.0)))
    }

    /// Whether the fire overlay covers the view: the server says the player burns and the
    /// player is no spectator. Fire resistance does not hide it.
    pub fn is_glowing(&self) -> bool {
        self.glowing
    }

    pub fn fire_overlay(&self) -> bool {
        self.on_fire && self.game_mode != GAME_MODE_SPECTATOR
    }

    pub fn frozen_ticks(&self) -> i32 {
        self.player.ticks_frozen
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

    fn effect_left(&self, name: &str) -> Option<i32> {
        self.status_effects()
            .find_map(|(effect, status)| (effect == name).then_some(status.duration))
    }

    /// What blindness, darkness and the water do to the view.
    pub fn sight(&self) -> SightState {
        self.sight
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

    /// Whether the first-person hand is drawn: a spectator has none.
    pub fn has_hand(&self) -> bool {
        self.game_mode != GAME_MODE_SPECTATOR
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

    /// The slot whose item the name above the hotbar is of: a key's change reaches it one tick
    /// after the hotbar (`1.21.11-shots-held-name`).
    pub fn named_slot(&self) -> i16 {
        self.named_slot
    }

    /// The ticks run since the last call.
    pub fn take_hud_ticks(&mut self) -> u32 {
        std::mem::take(&mut self.hud_ticks)
    }

    pub fn apply_held_slot(&mut self, slot: i32) {
        self.interactor.server_slot(slot);
    }

    pub fn apply_event(&mut self, event: &PlayEvent, out: &mut Vec<Outgoing>) -> bool {
        match event {
            PlayEvent::Position(sync) => self.apply_position(sync, out),
            PlayEvent::Ping(id) => out.push(Outgoing::Pong(Pong { id: *id })),
            PlayEvent::CookieRequest(_) => out.push(Outgoing::CookieResponse),
            PlayEvent::SpawnEntity(spawn) => {
                if self.spawned.len() < MAX_AGES || self.spawned.contains_key(&spawn.entity_id) {
                    self.spawned.insert(spawn.entity_id, self.world_ticks);
                }
                return false;
            }
            // The acknowledgement is the last packet; the player is gone until the next join.
            PlayEvent::StartConfiguration => {
                out.push(Outgoing::AcknowledgeConfiguration);
                self.leave_world();
                return false;
            }
            PlayEvent::PlayerRotation(rotation) => {
                self.apply_rotation(rotation);
                out.push(Outgoing::Move(MovePacket::Rot(MovePlayerRot {
                    yaw: self.player.yaw,
                    pitch: self.player.pitch,
                    flags: movement_flags(false, false),
                })));
            }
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
            PlayEvent::TeleportEntity(packet) if packet.entity_id == self.entity_id => {
                self.own_teleport.apply(&mut self.player, packet)
            }
            PlayEvent::PlayerInfoUpdate(update) => {
                if update.actions & ACTION_UPDATE_GAME_MODE != 0
                    && let Some(own) = update.entries.iter().find(|e| e.uuid == self.uuid)
                {
                    let spectator = own.game_mode == Some(PLAYER_SPECTATOR);
                    if spectator && !self.listed_spectator {
                        // Whoever falls or jumps stops in the air, and goes on sideways
                        // (`1.21.11-spectator-switch`). The game event alone does not do this
                        // (`1.21.11-spectator-unlisted`).
                        self.player.velocity[1] = 0.0;
                    }
                    self.listed_spectator = spectator;
                }
                return false;
            }
            PlayEvent::PlayerInfoRemove(remove) => {
                if remove.players.contains(&self.uuid) {
                    self.listed_spectator = false;
                }
                return false;
            }
            PlayEvent::GameEvent(event) if event.reason == GAME_EVENT_CHANGE_GAME_MODE => {
                let mode = event.value as i8;
                self.set_game_mode(mode);
            }
            PlayEvent::Cooldown(cooldown) => self
                .cooldowns
                .set(&cooldown.cooldown_group, cooldown.cooldown_ticks),
            // A swing the server gives our own arm (a bed, a sign): the real client swings it
            // and reports the swing like one of its own (`1.21.11-own-animate`).
            PlayEvent::Animate(packet)
                if packet.entity_id == self.entity_id
                    && matches!(packet.animation, ANIMATE_MAIN_HAND | ANIMATE_OFF_HAND) =>
            {
                let hand = if packet.animation == ANIMATE_OFF_HAND {
                    OFF_HAND
                } else {
                    MAIN_HAND
                };
                out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
            }
            PlayEvent::EntityEvent(packet)
                if packet.entity_id == self.entity_id
                    && packet.status == ENTITY_EVENT_USE_FINISHED =>
            {
                self.finish_use();
                return false;
            }
            _ => return false,
        }
        true
    }

    /// The server says the item in use is used up: one leaves the stack at once and a held key
    /// starts the next one in the same tick (`use_hold`). The last stew, potion or milk leaves its
    /// bowl, bottle or bucket in the hand (`eat_stew`, `eat_potion`, `eat_milk`). One that comes
    /// on top of a stack goes elsewhere and arrives with the server's slot.
    fn finish_use(&mut self) {
        if self.item_user.is_using() {
            self.item_user.stop();
            let left = self.remainders[usize::from(self.using_offhand)].clone();
            self.spend(self.using_offhand);
            self.leave(self.using_offhand, left);
        }
    }

    fn apply_attributes(&mut self, packet: &UpdateAttributes) {
        for attribute in &packet.attributes {
            let Some(name) = self.dig_data.attributes.name(attribute.id) else {
                continue;
            };
            self.attribute_bases.insert(attribute.id, attribute.base);
            let instance = AttributeInstance {
                base: attribute.base,
                modifiers: attribute
                    .modifiers
                    .iter()
                    // The physics adds the sprint bonus itself (`Player::sprint_speed`).
                    .filter(|m| m.id != SPRINTING_MODIFIER)
                    .map(|m| (m.id.clone(), (m.amount, m.operation)))
                    .collect(),
            };
            let exact = attribute_value(name, &instance);
            let value = exact as f32;
            let attributes = &mut self.player.attributes;
            match name {
                "minecraft:movement_speed" => {
                    let mut plain = instance.clone();
                    plain
                        .modifiers
                        .retain(|(id, _)| !EFFECT_SPEED_MODIFIERS.contains(&id.as_str()));
                    self.speed_without_effects = Some(attribute_value(name, &plain));
                    attributes.movement_speed = exact;
                    self.player.sprint_speed = attribute
                        .modifiers
                        .iter()
                        .any(|modifier| modifier.id == SPRINTING_MODIFIER);
                }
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
                "minecraft:camera_distance" => attributes.camera_distance = exact,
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
                (METADATA_SHARED_FLAGS, EntityDataValue::Byte(flags)) => {
                    // A late answer overwrites what the keys said since (`sprint_hit_late`).
                    self.player.sprinting = (*flags as u8) & SHARED_FLAG_SPRINTING != 0;
                    self.player.swimming = (*flags as u8) & SHARED_FLAG_SWIMMING != 0;
                    self.player.fall_flying = (*flags as u8) & SHARED_FLAG_GLIDING != 0;
                    self.on_fire = (*flags as u8) & SHARED_FLAG_ON_FIRE != 0;
                    self.glowing = (*flags as u8) & SHARED_FLAG_GLOWING != 0;
                    self.effect_marks.2 = (*flags as u8) & SHARED_FLAG_INVISIBLE != 0;
                }
                // Sleeping and dying have their own handling.
                (METADATA_POSE, EntityDataValue::Pose(id)) => {
                    let pose = Pose::from_id(*id);
                    if !matches!(pose, Pose::Sleeping | Pose::Dying) {
                        self.player.pose = pose;
                    }
                }
                (METADATA_AIR_SUPPLY, EntityDataValue::Int(air)) => self.air = *air,
                (METADATA_SCORE, EntityDataValue::Int(score)) => self.score = *score,
                (METADATA_SLEEPING_POS, EntityDataValue::OptionalBlockPos(bed)) => {
                    self.lie_down(bed.map(|bed| [bed.x, bed.y, bed.z]));
                }
                (METADATA_FROZEN_TICKS, EntityDataValue::Int(ticks)) => {
                    self.player.set_ticks_frozen(*ticks)
                }
                (METADATA_ADDITIONAL_HEARTS, EntityDataValue::Float(hearts)) => {
                    self.absorption = *hearts;
                }
                (METADATA_EFFECT_PARTICLES, EntityDataValue::Particles(particles)) => {
                    self.effect_marks.0.clone_from(particles);
                }
                (METADATA_EFFECTS_AMBIENT, EntityDataValue::Boolean(ambient)) => {
                    self.effect_marks.1 = *ambient;
                }
                (METADATA_ARROWS, EntityDataValue::Int(arrows)) => self.stuck[0] = *arrows,
                (METADATA_STINGS, EntityDataValue::Int(stings)) => self.stuck[1] = *stings,
                (METADATA_LIVING_FLAGS, EntityDataValue::Byte(flags)) => {
                    // The server ends a meal or drink by clearing the flag.
                    let mut active = (*flags as u8) & LIVING_FLAG_HAND_ACTIVE != 0;
                    if active && !self.item_user.is_using() {
                        self.using_offhand = (*flags as u8) & LIVING_FLAG_OFF_HAND != 0;
                        let hand = if self.using_offhand {
                            &self.offhand
                        } else {
                            &self.held
                        };
                        self.using_id = hand.item_id;
                        // A late answer about a bow that has left the hand starts nothing when
                        // the hand is empty (`bow_then_nothing_120`).
                        active = !hand.is_empty();
                    }
                    let held = self.active_use();
                    self.item_user
                        .server_flag(active, held.effects, held.block_delay);
                    self.player.use_effects = held.effects;
                    self.player.spin_attack = (*flags as u8) & LIVING_FLAG_SPIN_ATTACK != 0;
                }
                _ => {}
            }
        }
    }

    fn effect_slot(&mut self, effect_id: i32) -> Option<&mut u16> {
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
            "minecraft:weaving" => Some(&mut self.player.effects.weaving),
            _ => None,
        }
    }

    fn apply_effect(&mut self, packet: &UpdateMobEffect) {
        // Whatever is sent, the real client keeps 0 to 255 (`1.21.11-attribute-values`).
        let amplifier = packet.amplifier.clamp(0, i32::from(u8::MAX));
        self.status.insert(
            packet.effect_id,
            ActiveEffect {
                amplifier,
                duration: packet.duration,
                ambient: packet.flags & EFFECT_FLAG_AMBIENT != 0,
                show_icon: packet.flags & EFFECT_FLAG_ICON != 0,
                show_particles: packet.flags & EFFECT_FLAG_PARTICLES != 0,
            },
        );
        if packet.flags & EFFECT_FLAG_BLEND == 0 {
            match self.dig_data.effects.name(packet.effect_id) {
                Some("minecraft:nausea") => self.nausea = [1.0; 2],
                Some("minecraft:darkness") => self.sight.darken_at_once(),
                _ => {}
            }
        }
        if let Some(slot) = self.effect_slot(packet.effect_id) {
            *slot = amplifier as u16 + 1;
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

    /// The time left runs down to zero, and there the effect waits for the server to take it away:
    /// 20 ticks of slow falling went on for 115 without a Remove Mob Effect, and ended on the tick
    /// after one (oracle run 52778887234).
    fn count_effects_down(&mut self) {
        for effect in self.status.values_mut() {
            if effect.duration != EFFECT_INFINITE {
                effect.duration = (effect.duration - 1).max(0);
            }
        }
    }

    /// The block being dug in survival and its break progress (0 to 1).
    pub fn dig_progress(&self) -> Option<(BlockPos, f32)> {
        self.interactor.dig_progress()
    }

    /// Whether a dig was started and is still going, as the real client's `isDestroying`.
    pub fn is_destroying(&self) -> bool {
        self.interactor.is_destroying()
    }

    fn eye_in_water(&self, world: &impl CollisionWorld) -> bool {
        let [x, y, z] = self.player.position;
        let eye = y + f64::from(self.player.eye_height());
        crate::v774_view::point_in_water(world, [x, eye, z])
    }

    /// Restarts the attack charge when the main hand holds another item than in the last tick, as
    /// vanilla does after its charge counter goes up. A smaller stack or a worn sword goes on
    /// charging (`drop`, `sprint_hit_hold`).
    fn track_held_item(&mut self, world: &impl CollisionWorld) {
        self.refresh_hands(world);
        if self.held.item_id != self.last_held {
            self.last_held = self.held.item_id;
            self.interactor.reset_attack();
        }
        let Some(view) = world.dig_world() else {
            return;
        };
        let (inventory, lookups) = (&view.world.inventory, &view.world.registries);
        let selected = self.selected_menu_slot();
        self.player.has_glider = WornOn::ALL.into_iter().any(|on| {
            let stack = self.own_slot(inventory, on.own_slot(selected));
            self.dig_data.glides(stack, on, lookups)
        });
        let leather = |slot: usize, piece: &str| {
            view.world
                .inventory
                .player_slots
                .get(slot)
                .filter(|item| !item.is_empty())
                .and_then(|item| {
                    self.dig_data
                        .item_name(item.item_id, &view.world.registries)
                })
                .is_some_and(|name| {
                    without_minecraft_prefix(name)
                        .strip_prefix("leather_")
                        .is_some_and(|rest| rest == piece)
                })
        };
        self.player.wears_leather_boots = leather(FEET_MENU_SLOT, "boots");
        self.player.wears_leather_armour = self.player.wears_leather_boots
            || leather(HEAD_MENU_SLOT, "helmet")
            || leather(CHEST_MENU_SLOT, "chestplate")
            || leather(LEGS_MENU_SLOT, "leggings");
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

    fn held_item_name<'a>(&'a self, view: &WorldCollider<'a>) -> Option<&'a str> {
        let menu = player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))?;
        let held = view.world.inventory.player_slots.get(menu)?;
        if held.is_empty() {
            return None;
        }
        self.dig_data
            .item_name(held.item_id, &view.world.registries)
    }

    fn held_tool<'a>(&'a self, view: &WorldCollider<'a>) -> Option<&'a Tool> {
        let menu = player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))?;
        let held = view.world.inventory.player_slots.get(menu)?;
        if held.is_empty() {
            return None;
        }
        self.dig_data.tool(held.item_id, &view.world.registries)
    }

    /// Creative mode cannot break blocks with swords, spears, tridents, maces or debug
    /// sticks (Minecraft Wiki, Breaking; `creative_sword` oracle trace).
    fn creative_can_break(&self, world: &impl CollisionWorld) -> bool {
        let Some(view) = world.dig_world() else {
            return true;
        };
        let Some(item) = self.held_item_name(&view) else {
            return true;
        };
        let short = item.strip_prefix("minecraft:").unwrap_or(item);
        !short.ends_with("_sword")
            && !short.ends_with("_spear")
            && !matches!(short, "trident" | "mace" | "debug_stick")
    }

    /// How many ticks an own blow takes that is not a stab.
    pub fn blow_ticks(&self) -> i32 {
        self.dig_effects.blow_ticks()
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
        self.look_ray(world, self.player.attributes.block_interaction_range)
    }

    /// The block the player looks at within `reach`.
    pub fn look_ray(&self, world: &impl CollisionWorld, reach: f64) -> Option<BlockHit> {
        if !self.positioned {
            return None;
        }
        let (eye, direction) = self.view_ray();
        raycast_pick_block_in(
            world,
            eye,
            direction,
            reach,
            &mut self.raycast_scratch.borrow_mut(),
        )
    }

    /// The id of the entity under the crosshair.
    pub fn looked_entity(
        &self,
        world: &mako_world_v774::World,
        collider: &impl CollisionWorld,
    ) -> Option<i32> {
        let block = self.crosshair_hit(collider);
        let targets = self.targets_in_reach(world);
        self.crosshair_entity(block.as_ref(), targets)
            .map(|entity| entity.id)
    }

    fn interact(&mut self, packets: Vec<InteractionPacket>, out: &mut Vec<Outgoing>) {
        out.extend(packets.into_iter().map(Outgoing::Interact));
    }

    /// A click of the attack key.
    fn attack(&mut self, world: &impl CollisionWorld, aim: Aim, out: &mut Vec<Outgoing>) {
        // A spectator attacks an entity (the server then puts the camera in it) without a
        // swing, and nothing else: no dig, no swing at a block or at air (measured). A click at
        // air still restarts the charge (`spectator_air`).
        if self.game_mode == GAME_MODE_SPECTATOR {
            if let Some(entity) = aim.entity {
                out.push(Outgoing::Interact(InteractionPacket::Attack(Interact {
                    target: entity.id,
                    kind: InteractKind::Attack,
                    sneaking: self.player.crouching,
                })));
            } else if aim.block.is_none() {
                self.interactor.reset_attack();
            }
            return;
        }
        if self.miss_delay > 0 || self.interactor.attack_strength(0.0) < self.held_attack.min_charge
        {
            return;
        }
        // A spear stabs whatever is in front of it; the server finds out whom it hits
        // (`spear_mid`, `spear_out`, `spear_mine`).
        if self.held_attack.stabs {
            self.send_selected_before(out.len(), out);
            self.sound_of_stab(world);
            let packets = self.interactor.stab();
            out.extend(packets.map(Outgoing::Interact));
            return;
        }
        if aim.entity.is_some() && aim.not_hit {
            out.push(Outgoing::Interact(self.interactor.swing_in(MAIN_HAND)));
            return;
        }
        let Aim { block, entity, .. } = aim;
        // The block another click of this tick broke is air now (`click_twice_dig`).
        let gone = block.is_some_and(|hit| self.broken_now == Some(hit.pos));
        // A click on a block that may not be broken only swings, and the charge stays (`dig_hand`).
        let kept_out = |hit: BlockHit| {
            !self.may_break(world, hit.pos) || !v774_border::holds(&self.border, hit.pos)
        };
        if entity.is_none() && !gone && block.is_some_and(kept_out) {
            out.push(Outgoing::Interact(self.interactor.swing_in(MAIN_HAND)));
            return;
        }
        let block = block.filter(|_| !gone);
        let speed = if entity.is_some() {
            0.0
        } else {
            self.dig_speed(world, block.as_ref())
        };
        let strength = self.interactor.attack_strength(0.5);
        if entity.is_none() && block.is_none() && !self.player.abilities.instabuild {
            self.miss_delay = MISS_DELAY_TICKS;
        }
        let breaks = entity.is_none()
            && block.is_some()
            && if self.player.abilities.instabuild {
                self.creative_can_break(world)
            } else {
                speed >= 1.0
            };
        self.suppress_dig_continue = breaks || gone;
        if breaks {
            self.broken_now = block.map(|hit| hit.pos);
        }
        self.check_dig_tool();
        self.interactor.press_attack(
            entity,
            block.as_ref(),
            self.player.crouching,
            self.player.abilities.instabuild,
            speed,
            &mut self.interaction_scratch,
        );
        if let Some(hit) = entity {
            self.note_blow(hit.id, strength);
        }
        if entity.is_some_and(|hit| self.is_player(world, hit.id))
            && attack_knocks_back(
                self.player.attributes.attack_knockback,
                self.player.sprinting,
                strength,
            )
        {
            self.player.slow_after_hit();
        }
        let at = out.len();
        self.send_dig(out);
        // Only an attack on an entity tells the server a slot chosen in the same tick.
        if entity.is_some() {
            self.send_selected_before(at, out);
        }
    }

    pub(crate) fn note_blow(&mut self, target: i32, strength: f32) {
        let player = &self.player;
        if AttackCooldown::is_full_charge(strength)
            && player.fall_distance > 0.0
            && !player.on_ground
            && !player.on_climbable
            && !player.in_water
            && !player.sprinting
            && self.riding.is_none()
            && !self.has_effect("minecraft:blindness")
        {
            self.crit_blow = Some(target);
        }
    }

    pub(crate) fn take_crit_blow(&mut self, target: i32) -> bool {
        self.crit_blow.take_if(|struck| *struck == target).is_some()
    }

    /// Only a hit on another player slows the attacker on the client; mobs, armor stands and
    /// mannequins do not (`1.21.11-sprint-hit`).
    fn is_player(&self, world: &impl CollisionWorld, id: i32) -> bool {
        world.dig_world().is_some_and(|view| {
            view.world.entities.get(id).is_some_and(|entity| {
                view.world.registries.entity_type_name(entity.kind) == Some("minecraft:player")
            })
        })
    }

    /// Whether the game mode lets the main hand break the block at `at`: in Adventure Mode only with
    /// an item whose `can_break` names it (`dig_*`, `instant_*`).
    fn may_break(&self, world: &impl CollisionWorld, at: [i32; 3]) -> bool {
        match self.game_mode {
            GAME_MODE_SPECTATOR => false,
            GAME_MODE_ADVENTURE => self.works_on(world, &self.held, at, v774_adventure::can_break),
            _ => true,
        }
    }

    /// Whether `stack` may be used on the block at `at`: in Adventure Mode only when its
    /// `can_place_on` names it (`use_stone`, `use_water`, `use_flint`).
    fn may_use_on(&self, world: &impl CollisionWorld, stack: &Slot, at: [i32; 3]) -> bool {
        self.game_mode != GAME_MODE_ADVENTURE
            || self.works_on(world, stack, at, v774_adventure::can_place_on)
    }

    fn works_on(
        &self,
        world: &impl CollisionWorld,
        stack: &Slot,
        at: [i32; 3],
        rule: fn(&Slot, mako_world_v774::BlockState, &BlockRegistry, &RegistryLookups) -> bool,
    ) -> bool {
        world.dig_world().is_some_and(|view| {
            self.block_now(&view, at)
                .is_some_and(|state| rule(stack, state, view.registry, &view.world.registries))
        })
    }

    /// Who may not break the block starts no dig. One that ran when the game mode changed goes on
    /// while the crosshair is on its block, waits over another block and ends over air or an entity
    /// (`spectator_dig`, `spectator_turn`, `spectator_away`, `spectator_mob`).
    fn goes_on_digging(&mut self, aim: Aim, out: &mut Vec<Outgoing>) -> bool {
        let Some(hit) = aim.block.filter(|_| aim.entity.is_none()) else {
            if let Some(packet) = self.interactor.interrupt() {
                self.interactor.restart_charge();
                out.push(Outgoing::Interact(packet));
            }
            return false;
        };
        // Nor does it go on with another item in the hand (`switch_item`).
        self.send_selected_before(out.len(), out);
        self.check_dig_tool();
        self.interactor.is_target(&hit)
    }

    /// The attack key after the clicks of the tick: held it digs on, let go it stops.
    fn keep_attacking(&mut self, world: &impl CollisionWorld, aim: Aim, out: &mut Vec<Outgoing>) {
        // With a spear in the hand a dig neither goes on nor stops (`spear_mine`).
        if self.held_attack.stabs {
            return;
        }
        let stopped = std::mem::take(&mut self.suppress_dig_continue);
        if !self.attack_held {
            self.miss_delay = 0;
            let packets = self.interactor.release_attack();
            if !packets.is_empty() {
                self.interactor.restart_charge();
            }
            self.interact(packets, out);
            return;
        }
        // A click that breaks its target does not continue through the now-broken block on the
        // same tick (`creative_stone_chain` and `held_instant_slime_chain` oracle traces).
        if stopped {
            self.miss_delay = 0;
            return;
        }
        if self.miss_delay > 0 || self.item_user.is_using() {
            return;
        }
        let adventure = self.game_mode == GAME_MODE_ADVENTURE;
        self.kept_out = match aim.block {
            _ if self.game_mode == GAME_MODE_SPECTATOR => true,
            _ if aim.entity.is_some() => false,
            Some(hit) => {
                !self.may_break(world, hit.pos) || !v774_border::holds(&self.border, hit.pos)
            }
            // Over air an adventurer's dig ends (`walk_match`). One in survival ends only if it
            // waited over a block out of reach (`survival_onto_outside`).
            None => adventure || self.kept_out,
        };
        if self.kept_out && !self.goes_on_digging(aim, out) {
            return;
        }
        if aim.entity.is_some() {
            if let Some(packet) = self.interactor.interrupt() {
                self.interactor.restart_charge();
                out.push(Outgoing::Interact(packet));
            }
            return;
        }
        let hit = aim.block;
        if hit.is_some() {
            self.send_selected_before(out.len(), out);
        }
        let speed = self.dig_speed(world, hit.as_ref());
        self.check_dig_tool();
        self.interactor.continue_attack(
            hit.as_ref(),
            self.player.abilities.instabuild,
            speed,
            &mut self.interaction_scratch,
        );
        self.send_dig(out);
    }

    fn check_dig_tool(&mut self) {
        let other = !same_item(&self.held, &self.dig_tool);
        self.interactor.set_other_tool(other);
    }

    fn send_dig(&mut self, out: &mut Vec<Outgoing>) {
        let starts = |packet: &InteractionPacket| matches!(packet, InteractionPacket::Action(action) if action.status == 0);
        if self.interaction_scratch.iter().any(starts) && !same_item(&self.held, &self.dig_tool) {
            self.dig_tool = self.held.clone();
        }
        out.extend(self.interaction_scratch.drain(..).map(Outgoing::Interact));
    }

    /// The attack charge the attack indicator shows.
    pub fn attack_strength(&self) -> f32 {
        self.interactor.attack_strength(0.0)
    }

    /// The fully charged indicator: the charge is full, it takes more than 5 ticks, and the
    /// crosshair is on an entity that `is_living` accepts.
    pub fn attack_ready<T, I>(
        &self,
        world: &impl CollisionWorld,
        targets: T,
        is_living: impl Fn(i32) -> bool,
    ) -> bool
    where
        T: Fn() -> I,
        I: IntoIterator<Item = PickTarget>,
        I::IntoIter: Clone,
    {
        if !self.positioned
            || self.attack_strength() < 1.0
            || self.interactor.attack_period() <= ATTACK_READY_MIN_PERIOD
        {
            return false;
        }
        let hit = self.crosshair_hit(world);
        self.weapon_target(hit.as_ref(), targets())
            .or_else(|| self.crosshair_entity(hit.as_ref(), targets()))
            .is_some_and(|entity| is_living(entity.id))
    }

    /// Where a click aims from and to: the player's eyes and look, or those of the entity the
    /// camera sits in (`aim_*` in `scenarios/1.21.11-network/camera_aim.json`).
    fn view_ray(&self) -> ([f64; 3], [f64; 3]) {
        let (feet, eye, yaw, pitch) = match &self.view {
            Some(view) => (view.feet, view.eye, view.yaw, view.pitch),
            None => (
                self.player.position,
                self.player.eye_height(),
                self.player.yaw,
                self.player.pitch,
            ),
        };
        let [x, y, z] = feet;
        ([x, y + f64::from(eye), z], view_vector(yaw, pitch))
    }

    fn eye_array(&self) -> [f64; 3] {
        self.view_ray().0
    }

    /// Whether there is a crosshair to draw. A spectator only has one over something whose
    /// screen it can open.
    pub fn crosshair_shown(
        &self,
        world: &mako_world_v774::World,
        registry: &mako_world_v774::BlockRegistry,
        collider: &impl CollisionWorld,
    ) -> bool {
        if self.game_mode != GAME_MODE_SPECTATOR {
            return true;
        }
        let block = self.crosshair_hit(collider);
        let targets = self.targets_in_reach(world);
        match self.crosshair_entity(block.as_ref(), targets) {
            Some(entity) => world
                .entities
                .get(entity.id)
                .and_then(|entity| world.registries.entity_type_name(entity.kind))
                .is_some_and(spectator_opens_entity),
            None => block
                .and_then(|hit| world.block(hit.pos[0], hit.pos[1], hit.pos[2]))
                .is_some_and(|state| {
                    registry.block_name(state).is_some_and(|name| {
                        spectator_opens_block(name, registry.property(state, "has_book"))
                    })
                }),
        }
    }

    /// Where the client has an entity: a mob walks toward the place the server gave it in three
    /// ticks, and the crosshair and pushing go by that (`1.21.11-pvp-moving`). Objects jump there
    /// (`1.21.11-every-type`), but shots, TNT and falling blocks fly on by themselves.
    pub fn place_of(&self, entity: &mako_world_v774::Entity) -> [f64; 3] {
        self.flying.place(entity).unwrap_or_else(|| {
            self.others
                .of(entity)
                .map_or(entity.position, |motion| motion.place(entity))
        })
    }

    /// The entities the crosshair may target whose box can come within `reach` of `at`. Not among
    /// them: players in spectator mode, the own mount, and whoever rides it too (`bot_spectator`,
    /// `mount_horse_55`, `boat_passenger_180`). Whoever rides the player is only hit while one of them
    /// is around its eye (`shulker_on_own_head` and `own_rider_in_the_way` in
    /// `1.21.11-carried-clicks`).
    fn targets_near<'a>(
        &'a self,
        world: &'a World,
        at: [f64; 3],
        reach: f64,
    ) -> impl Iterator<Item = PickTarget> + Clone + use<'a> {
        let scale = self.scale_attribute_id();
        let mount = self.vehicle_id();
        let riders = mount.and_then(|id| world.entities.get(id));
        let riders = riders.map_or(&[][..], |mount| &mount.passengers);
        let covered = self.aboard.iter().any(|id| {
            let [x, y, z] = at;
            world.entities.get(*id).is_some_and(|entity| {
                let name = world.registries.entity_type_name(entity.kind);
                name.and_then(|name| {
                    PickTarget::from_entity(name, entity, self.place_of(entity), scale)
                })
                .is_some_and(|target| target.bounds.contains_point(x, y, z))
            })
        });
        let one = move |entity: &mako_world_v774::Entity| {
            let name = world.registries.entity_type_name(entity.kind)?;
            let place = self.place_of(entity);
            let left_out = !PickTarget::may_reach(name, entity, place, scale, at, reach)
                || Some(entity.id) == mount
                || riders.contains(&entity.id)
                || !covered && self.aboard.contains(&entity.id)
                || name == "minecraft:player" && is_spectating(world, entity);
            if left_out {
                return None;
            }
            let target = match Hanging::of(name, &world.registries, entity) {
                Some(Hanging { min, max, .. }) => PickTarget {
                    id: entity.id,
                    bounds: Aabb::new(min[0], min[1], min[2], max[0], max[1], max[2]),
                    order: Default::default(),
                },
                None => PickTarget::from_entity(name, entity, place, scale)?,
            };
            let order = self.others.get(entity.id).map(|motion| motion.order());
            Some(PickTarget {
                order: order.unwrap_or_default(),
                ..target
            })
        };
        world.entities.iter().flat_map(move |entity| {
            let name = world.registries.entity_type_name(entity.kind);
            let targets = if name == Some("minecraft:ender_dragon") {
                self.dragon_targets(entity)
            } else {
                let mut targets = [None; DRAGON_PARTS];
                targets[0] = one(entity);
                targets
            };
            targets.into_iter().flatten()
        })
    }

    /// The dragon itself is never hit, its parts are: a click names the part's own id.
    fn dragon_targets(
        &self,
        entity: &mako_world_v774::Entity,
    ) -> [Option<PickTarget>; DRAGON_PARTS] {
        let parts = self.others.get(entity.id).and_then(|motion| {
            let flight = self.others.flight(entity.id)?;
            flight.parts(self.place_of(entity), motion.raw().yaw, dragon_sits(entity))
        });
        let order = self.others.get(entity.id).map(|motion| motion.order());
        std::array::from_fn(|index| {
            let part = parts.as_ref()?[index];
            let [x, y, z] = part.feet;
            Some(PickTarget {
                // The server chooses the id, so it may be the last there is.
                id: entity.id.wrapping_add(1 + index as i32),
                bounds: Aabb::from_feet(x, y, z, part.width, part.height),
                order: order.unwrap_or_default(),
            })
        })
    }

    /// Follows the entities the server moved, as the real client does after its own player.
    fn follow_others(&mut self, world: &impl CollisionWorld) {
        if let Some(view) = world.dig_world() {
            self.others.track_rules(&view.world.entities, |entity| {
                let name = view.world.registries.entity_type_name(entity.kind);
                motion_rules_for(name.unwrap_or(""), entity)
            });
            let still = view.world.ui.ticking.still();
            self.others.freeze(still, &view.world.entities, |entity| {
                view.world.runs_frozen(entity, self.entity_id)
            });
            self.others
                .set_scale_attribute(self.dig_data.scale_attribute);
            self.others.advance(TICK_SECONDS, &view.world.entities);
            let (feet, height) = (self.player.position, f64::from(self.height()));
            self.others
                .seat_on_own(&self.riders, feet, height, false, &view.world.entities);
            self.flying.tick(
                &view.world.entities,
                |kind| view.world.registries.entity_type_name(kind),
                |entity| !still || view.world.runs_frozen(entity, self.entity_id),
                world,
            );
        }
    }

    /// Every entity pushes the player as it takes its own step, from the place it stepped to
    /// (`push_moving`).
    fn push_apart(&mut self, world: &impl CollisionWorld) {
        let mut pushers = std::mem::take(&mut self.pushers);
        pushers.clear();
        if let Some(view) = world.dig_world()
            && self.player.can_be_pushed(world)
        {
            pushers.extend(self.pushing.iter().filter_map(|id| {
                let entity = view.world.entities.get(*id)?;
                let name = view.world.registries.entity_type_name(entity.kind)?;
                let place = self.place_of(entity);
                let target =
                    PickTarget::from_entity(name, entity, place, self.scale_attribute_id())?;
                let reach = if vehicle::is_boat(name) {
                    // Whoever stands higher than its bottom is not pushed (`boat_feet`).
                    if place[1] < self.player.position[1] {
                        return None;
                    }
                    BOAT_PUSH_REACH
                } else {
                    [0.0; 3]
                };
                Some(Pusher {
                    id: entity.id,
                    x: place[0],
                    z: place[2],
                    bounds: target.bounds.expand(reach[0], reach[1], reach[2]),
                })
            }));
        }
        let bounds = self.player.aabb();
        for boat in &mut self.waiting {
            let pusher = pushers.iter().find(|pusher| pusher.id == boat.id);
            if let Some([x, z]) = pusher.and_then(|by| self.player.push_from(&bounds, by)) {
                boat.push_boat([-x, -z]);
            }
        }
        // Whoever carries a rider stays put, what it walks into does not (`carrying_a_rider`).
        if self.riders.is_empty() {
            self.player.push_apart(&pushers);
        }
        self.pushers = pushers;
    }

    /// Whether the block under the crosshair gets its outline (`1.21.11-shots-outline`, oracle run
    /// 52132018792): not behind an entity, for a spectator only when it opens a screen, and in
    /// Adventure Mode only when the held item works on it.
    pub fn outline_shown(
        &self,
        world: &mako_world_v774::World,
        registry: &mako_world_v774::BlockRegistry,
        block: &BlockHit,
    ) -> bool {
        let Some(state) = world.block(block.pos[0], block.pos[1], block.pos[2]) else {
            return false;
        };
        let shown = match self.game_mode {
            GAME_MODE_SPECTATOR => registry.block_name(state).is_some_and(|name| {
                spectator_opens_block(name, registry.property(state, "has_book"))
            }),
            GAME_MODE_ADVENTURE => crate::v774_adventure::works_on(
                world.inventory.hotbar_item(self.selected_slot()),
                state,
                registry,
                &world.registries,
            ),
            _ => true,
        };
        // Looked at last, and only at entities near enough to be hit.
        shown
            && self
                .crosshair_entity(Some(block), self.targets_in_reach(world))
                .is_none()
    }

    /// The entity under the crosshair: nearer than the block under it and within the
    /// entity interaction range. The own player is never a target.
    fn crosshair_entity<T>(&self, block: Option<&BlockHit>, targets: T) -> Option<EntityHit>
    where
        T: IntoIterator<Item = PickTarget>,
        T::IntoIter: Clone,
    {
        let (eye, direction) = self.view_ray();
        let block_distance = block.map(|hit| self.block_distance(hit));
        let own = self.entity_id;
        let through = self.view.as_ref().and_then(Watched::entity);
        // Seen from outside the own body is a target like any other (`self_in_view_survival` in
        // `scenarios/1.21.11-network/camera_more.json`), but a spectator has none (`aim` in
        // `scenarios/1.21.11-spectator-camera`).
        let seen = self.view.is_some() && self.game_mode != GAME_MODE_SPECTATOR;
        let body = seen.then(|| PickTarget {
            id: own,
            bounds: self.player.aabb(),
            order: (0, 0, 0),
        });
        pick_entity(
            eye,
            direction,
            self.player.attributes.entity_interaction_range,
            block_distance,
            targets
                .into_iter()
                .filter(|target| target.id != own && Some(target.id) != through)
                .chain(body),
        )
    }

    /// The entities a click can meet from where it aims now, with metadata/attribute-adjusted
    /// boxes. Those out of reach of the hands and of the weapon, which a crowd in view mostly is,
    /// are left out. The iterator is lazy: no entity is inspected unless a click or the
    /// charged-attack indicator consumes it.
    pub fn points_at_entity(&self, world: &World, collider: &impl CollisionWorld) -> bool {
        let block = self.crosshair_hit(collider);
        self.crosshair_entity(block.as_ref(), self.targets_in_reach(world))
            .is_some()
    }

    pub fn targets_in_reach<'a>(
        &'a self,
        world: &'a World,
    ) -> impl Iterator<Item = PickTarget> + Clone + use<'a> {
        let hands = self.player.attributes.entity_interaction_range.abs();
        let weapon = self.held_attack.range.map_or(0.0, |range| {
            let [min, max] = self.reach(range).map(f64::from);
            min.max(max) + f64::from(range.margin)
        });
        self.targets_near(world, self.eye_array(), hands.max(weapon))
    }

    /// The entity a weapon with its own reach would hit.
    fn weapon_target(
        &self,
        block: Option<&BlockHit>,
        targets: impl IntoIterator<Item = PickTarget>,
    ) -> Option<EntityHit> {
        let range = self.held_attack.range?;
        let own = self.entity_id;
        let through = self.view.as_ref().and_then(Watched::entity);
        let (eye, direction) = self.view_ray();
        pick_in_reach(
            eye,
            direction,
            self.reach(range).map(f64::from),
            f64::from(range.margin),
            block.map(|hit| self.block_distance(hit)),
            targets
                .into_iter()
                .filter(|target| target.id != own && Some(target.id) != through),
        )
    }

    fn block_distance(&self, hit: &BlockHit) -> f64 {
        let eye = self.eye_array();
        let [dx, dy, dz] = std::array::from_fn(|axis| hit.hit[axis] - eye[axis]);
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    fn reach(&self, range: v774_item_attack::AttackRange) -> [f32; 2] {
        if self.player.abilities.instabuild {
            range.creative
        } else {
            range.survival
        }
    }

    /// Network id of the `minecraft:scale` attribute in the built-in attribute table.
    /// Vanilla does not send that registry during configuration, so the report id is
    /// the connection-independent network id.
    pub fn scale_attribute_id(&self) -> Option<i32> {
        self.dig_data.scale_attribute
    }

    pub fn set_uuid(&mut self, uuid: u128) {
        self.uuid = uuid;
    }

    /// What right-clicking `hit` does for one hand, before that hand's item use.
    ///
    /// The placement traces pin the client-side outcomes this models: action blocks and
    /// successful placements consume the click and swing; failed placement consumes it
    /// silently; other blocks fall through to Use Item or the next hand.
    fn hit_use_result(
        &self,
        world: &impl CollisionWorld,
        hit: &BlockHit,
        slot: &Slot,
        bypass_actions: bool,
    ) -> HitUseResult {
        let Some(view) = world.dig_world() else {
            return HitUseResult::Pass;
        };
        let [x, y, z] = hit.pos;
        let Some(state) = self.block_now(&view, [x, y, z]) else {
            return HitUseResult::Pass;
        };
        if !bypass_actions && self.programs(view.registry, state) {
            return HitUseResult::Swing;
        }
        let item_name = if slot.is_empty() {
            None
        } else {
            let Some(name) = self
                .dig_data
                .item_name(slot.item_id, &view.world.registries)
            else {
                return HitUseResult::Pass;
            };
            Some(name)
        };
        // Wire that reaches something keeps its shape and lets the click through.
        let joined = view.registry.short_name(state) == Some("redstone_wire")
            && !wire_is_alone(
                view.registry,
                |x, y, z| self.block_now(&view, [x, y, z]),
                hit.pos,
            );
        let taken = |item: Option<&str>| {
            (!joined)
                .then(|| click(view.registry, state, item))
                .flatten()
        };
        // A block that takes a stick reacts to whatever is held. Sneaking skips that, and so does a
        // click where a bell or a shelf does not react: the item then does what it would do on
        // plain stone (`1.21.11-bell-items`, run 53218969163).
        let height = hit.hit[1] - f64::from(y);
        let reacts =
            taken(Some("stick")).is_some() && faces_front(view.registry, state, hit.face, height);
        // One more candle goes into the block like any placement.
        let own_kind = item_name.is_some_and(|item| {
            view.registry
                .default_state(placed_block_name(item))
                .is_some_and(|placed| {
                    view.registry.block_name(placed) == view.registry.block_name(state)
                })
        });
        let skipped = if reacts {
            bypass_actions
        } else {
            front_only(view.registry, state)
        };
        let clicked = if skipped {
            view.registry
                .default_state("minecraft:stone")
                .and_then(|stone| click(view.registry, stone, item_name))
        } else if reacts || !own_kind {
            taken(item_name)
        } else {
            None
        };
        // The block still answers (a chest opens), the item does nothing to it.
        if !(reacts && !bypass_actions) && !self.may_use_on(world, slot, hit.pos) {
            return HitUseResult::Pass;
        }
        let how = BlockClick {
            item: item_name,
            yaw: self.player.yaw,
            height,
            hungry: self.player.food_level < FULL_FOOD || self.player.abilities.instabuild,
            item_only: bypass_actions,
        };
        let changes = click_changes(view.registry, |at| self.block_now(&view, at), hit.pos, how);
        if !changes.cells.is_empty() {
            self.clicked.replace(changes);
            return HitUseResult::Swing;
        }
        // A crystal that cannot stand there ends the click.
        if item_name == Some(END_CRYSTAL)
            && (clicked.is_none() || !reacts && !self.crystal_fits(&view, hit.pos))
        {
            return HitUseResult::Fail;
        }
        let takes = match clicked {
            Some(Click::Swing) => Some(HitUseResult::Swing),
            // The arm swings when the server says so (`apply_event`).
            Some(Click::ServerSwing) => Some(HitUseResult::Fail),
            Some(Click::Consume) => Some(HitUseResult::Consume),
            None => None,
        };
        // Fire that cannot burn there ends the click as well (`use_flint_match`).
        if takes.is_none() && item_name.is_some_and(v774_item_use::lights_fire) {
            return HitUseResult::Fail;
        }
        let block_item = !slot.is_empty()
            && self
                .dig_data
                .is_block_item(slot.item_id, &view.world.registries);
        // Food that is also a block (carrots) is eaten only where it cannot be planted.
        if let Some(takes) = takes
            && !(block_item && !reacts && takes == HitUseResult::Consume)
        {
            return takes;
        }
        let Some(item_name) = item_name.filter(|item| block_item && !floats(item)) else {
            return HitUseResult::Pass;
        };
        let Some(placed) = view.registry.default_state(placed_block_name(item_name)) else {
            return HitUseResult::Pass;
        };
        if self.placement_succeeds(&view, hit, placed) {
            HitUseResult::Swing
        } else {
            takes.unwrap_or(HitUseResult::Fail)
        }
    }

    fn placement_click(
        &self,
        hit: &BlockHit,
        target: [i32; 3],
    ) -> mako_integrated_server::v774::PlacementClick {
        let cell = |[x, y, z]: [i32; 3]| BlockPos { x, y, z };
        mako_integrated_server::v774::PlacementClick {
            clicked: cell(hit.pos),
            target: cell(target),
            face: hit.face.id(),
            cursor: [0, 1, 2].map(|i| hit.hit[i] - f64::from(hit.pos[i])),
            yaw: self.player.yaw,
            pitch: self.player.pitch,
            sneaking: self.player.crouching,
        }
    }

    /// Works out the cells the real client shows on the tick of the click, with the server's own
    /// rules (`mako_integrated_server::v774::predict_placement`).
    fn plan_placement(
        &self,
        view: &WorldCollider<'_>,
        hit: &BlockHit,
        state: mako_world_v774::BlockState,
        target: [i32; 3],
    ) {
        let mut plan = self.placed_plan.borrow_mut();
        plan.clear();
        let Some(name) = view.registry.short_name(state) else {
            return;
        };
        if name == "redstone_wire" {
            plan_wire(view, target, &mut plan);
            return;
        }
        let click = self.placement_click(hit, target);
        let placement = mako_integrated_server::v774::predict_placement(
            view.registry,
            Some(&view.world.registries),
            &mut ClientPlacementWorld { player: self, view },
            state,
            click,
        );
        let cells = placement.into_iter().flat_map(|placement| placement.cells);
        plan.extend(cells.map(|(at, cell)| (cell, [at.x, at.y, at.z])));
    }

    /// The block at `at` after the clicks of this tick so far: the world only takes what they
    /// placed and broke once the tick is over (`click_twice_place`, `click_dig_place`).
    fn block_now(
        &self,
        view: &WorldCollider<'_>,
        at: [i32; 3],
    ) -> Option<mako_world_v774::BlockState> {
        let placed = self.predicted_placements.iter().rev();
        match placed.into_iter().find(|(_, cell, _)| *cell == at) {
            Some((state, ..)) => Some(*state),
            None if self.broken_now == Some(at) => Some(mako_world_v774::AIR),
            None => view.world.block(at[0], at[1], at[2]),
        }
    }

    /// Whether the client predicts that placing `state` against `hit` succeeds. This is
    /// intentionally limited to facts the client itself can know: a replaceable target
    /// cell, what holds the block and the inside-player collision check.
    fn placement_succeeds(
        &self,
        view: &WorldCollider<'_>,
        hit: &BlockHit,
        state: mako_world_v774::BlockState,
    ) -> bool {
        let click = self.placement_click(hit, hit.pos);
        let found = mako_integrated_server::v774::find_target(
            view.registry,
            Some(&view.world.registries),
            &mut ClientPlacementWorld { player: self, view },
            state,
            click,
        );
        let Some(found) = found else {
            return false;
        };
        let at = [found.at.x, found.at.y, found.at.z];
        if !self.can_stand(view, state, at, hit.face) {
            return false;
        }
        if let Some(grown) = found.grown {
            self.plan_single(grown, at);
        } else {
            self.plan_placement(view, hit, state, at);
            let bed = view
                .registry
                .short_name(state)
                .is_some_and(|name| name.ends_with("_bed"));
            // No room for the head.
            if bed && self.placed_plan.borrow().is_empty() {
                return false;
            }
        }
        self.placed.set(Some((state, at)));
        true
    }

    fn plan_single(&self, state: mako_world_v774::BlockState, at: [i32; 3]) {
        let mut plan = self.placed_plan.borrow_mut();
        plan.clear();
        plan.push((state, at));
    }

    /// Whether `state` stays in the cell and nobody stands in its way.
    fn can_stand(
        &self,
        view: &WorldCollider<'_>,
        state: mako_world_v774::BlockState,
        [x, y, z]: [i32; 3],
        face: Dir,
    ) -> bool {
        let light = view
            .world
            .sky_light(x, y, z)
            .max(view.world.block_light(x, y, z));
        let mut spot = Spot {
            registry: view.registry,
            tags: Some(&view.world.registries),
            block_at: |x, y, z| self.block_now(view, [x, y, z]),
            at: [x, y, z],
            light: light.map_or(0..=15, |light| light..=light),
            face,
        };
        if !spot.holds(state) {
            return false;
        }
        let physics = classify_block(view.registry, state);
        let mut boxes = self.raycast_scratch.borrow_mut();
        boxes.clear();
        push_block_boxes(physics, x, y, z, &mut boxes);
        let player = self.player.aabb();
        // `place_inside_remote_player` sends Use Item On without a swing when another
        // player's box overlaps the full-block target cell.
        boxes.is_empty()
            || (!boxes.iter().any(|block| player.intersects(block))
                && !self.somebody_in(view.world, [x, y, z], &boxes))
    }

    /// Whether an entity is in the way of a block with these boxes. That is another question than
    /// whether it can be hit: a frame is not, the own mount is (`1.21.11-place-into`).
    fn somebody_in(&self, world: &World, cell: [i32; 3], boxes: &[Aabb]) -> bool {
        let scale = self.scale_attribute_id();
        // The boxes of a block stay within 2 blocks of its middle.
        let middle = cell.map(|v| f64::from(v) + 0.5);
        world.entities.iter().any(|entity| {
            let Some(name) = world.registries.entity_type_name(entity.kind) else {
                return false;
            };
            let place = self.place_of(entity);
            if entity.id == self.entity_id
                || !sizes::entity_size(name).is_some_and(|size| size.obstructs)
                || !PickTarget::may_reach(name, entity, place, scale, middle, 2.0)
                || name == "minecraft:player" && is_spectating(world, entity)
            {
                return false;
            }
            PickTarget::from_entity(name, entity, place, scale)
                .is_some_and(|body| boxes.iter().any(|block| body.bounds.intersects(block)))
        })
    }

    /// A lily pad or frogspawn goes on top of the still water or ice the player looks at.
    fn float_succeeds(&self, world: &impl CollisionWorld, stack: &Slot, item: &str) -> bool {
        let Some(view) = world.dig_world() else {
            return false;
        };
        let hit = raycast_still_water(
            world,
            view,
            self.eye_array(),
            view_vector(self.player.yaw, self.player.pitch),
            self.player.attributes.block_interaction_range,
            &mut self.raycast_scratch.borrow_mut(),
        );
        let (Some(hit), Some(state)) = (hit, view.registry.default_state(item)) else {
            return false;
        };
        let at = [hit.pos[0], hit.pos[1] + 1, hit.pos[2]];
        let free = view
            .world
            .block(at[0], at[1], at[2])
            .is_some_and(|current| view.registry.can_replace(current, state));
        if !free
            || !self.can_stand(&view, state, at, Dir::Up)
            || !self.may_use_on(world, stack, hit.pos)
        {
            return false;
        }
        self.placed.set(Some((state, at)));
        self.plan_single(state, at);
        true
    }

    /// What waxing, unwaxing or scraping the block under the crosshair looks like: the server
    /// tells everyone but the player who did it (Minecraft Wiki, Honeycomb and Axe).
    fn tool_use_on(
        &self,
        world: &impl CollisionWorld,
        hit: &BlockHit,
        offhand: bool,
        bypass_actions: bool,
    ) -> Option<ToolUse> {
        let view = world.dig_world()?;
        let [x, y, z] = hit.pos;
        let state = view.world.block(x, y, z)?;
        // A door or chest that opens at any click took this one.
        if !bypass_actions && click(view.registry, state, Some("stick")).is_some() {
            return None;
        }
        let stack = if offhand { &self.offhand } else { &self.held };
        let item = self
            .dig_data
            .item_name(stack.item_id, &view.world.registries)?;
        tool_use(item, view.registry.short_name(state)?).map(|event| ToolUse { event, at: hit.pos })
    }

    pub fn take_tool_use(&mut self) -> Option<ToolUse> {
        self.tool_use.take()
    }

    /// Puts the block of the last successful placement into the client's world.
    fn show_placed(&mut self, sequence: i32, offhand: bool) {
        if let Some((state, at)) = self.placed.take() {
            self.spend_on_block(offhand);
            // The real client puts the block in its world right away, so a sneaking bridger stands
            // on it the same tick. The server's block update, which it also sends to reject a
            // placement, replaces the predicted state.
            let plan = std::mem::take(&mut *self.placed_plan.borrow_mut());
            for (cell, at) in plan {
                self.predicted_placements.push((cell, at, sequence));
                self.predicted_cells.push((cell, at));
            }
            self.motion_sounds.push(MotionSound {
                kind: MotionKind::Place { state },
                at: at.map(|v| f64::from(v) + 0.5),
                probe: at.map(|v| f64::from(v) + 0.5),
                tick: self.tick_count,
            });
        }
    }

    /// A click on a block that took one of the stack or, in Creative Mode, any click that worked: the hand
    /// rises again (`hand_flint_floor`, `hand_flint_creative` and, for a crystal, `spend_more`).
    fn spend_on_block(&mut self, offhand: bool) {
        let last = !self.player.abilities.instabuild && self.hand(offhand).count == 1;
        if last {
            self.hand_motion.emptied(offhand);
        } else {
            self.hand_motion.used(offhand);
        }
        self.spend(offhand);
    }

    /// A click on a block that leaves the held stack to the server (`spend_things`): in Creative Mode
    /// the hand comes up again at once (`spend_creative`).
    fn held_on_block(&mut self, offhand: bool) {
        if self.player.abilities.instabuild && !self.hand(offhand).is_empty() {
            self.hand_motion.used(offhand);
        } else {
            self.hand_motion.left_to_server();
        }
    }

    /// Fills one of the held bottles at a hive. The server says where the honey goes unless it was
    /// the last bottle (`spend_plants`, `spend_creative`).
    fn fill_with_honey(&mut self, world: &impl CollisionWorld, offhand: bool) {
        if self.hand(offhand).count == 1 {
            self.hand_motion.emptied(offhand);
        } else {
            self.hand_motion.used(offhand);
        }
        self.hand_motion.allow_shrink();
        self.shrink(offhand, 1);
        let honey = world.dig_world().and_then(|view| {
            let lookups = &view.world.registries;
            self.dig_data.stack_of("minecraft:honey_bottle", 1, lookups)
        });
        if let Some(honey) = honey {
            self.leave(offhand, honey);
        }
    }

    /// Puts a block that a click changed into the client's world, until the server's answer comes.
    fn show_changed(&mut self, cell: PlacedCell, sequence: i32) {
        let (state, at) = cell;
        self.predicted_placements.push((state, at, sequence));
        self.predicted_cells.push(cell);
    }

    /// One use attempt. Each hand first sends Use Item On for a block under the
    /// crosshair, including an empty hand (`empty_plain`). A block action or placement
    /// consumes the click; otherwise a non-empty hand sends Use Item, and only then may
    /// the next hand try. A miss skips empty hands entirely (`miss_empty` /
    /// `offhand_miss_stone`).
    fn use_item(&mut self, world: &impl CollisionWorld, aim: Aim, out: &mut Vec<Outgoing>) {
        // Nothing gets shorter in empty hands (`bundle_switch`).
        if !self.held.is_empty() || !self.offhand.is_empty() {
            self.hand_motion.allow_shrink();
        }
        // An entity only the weapon reaches still hides the block behind it.
        let hit = aim.block.filter(|_| aim.entity.is_none());
        if let Some(target) = self.entity_to_use(world, aim) {
            // Nor does anything happen on an entity in a block beyond the world border, whatever
            // the hands hold (`use_villager_*` in `1.21.11-border-rule`).
            if self
                .entity_block(world, target.0)
                .is_none_or(|at| v774_border::holds(&self.border, at))
            {
                self.use_on_entity(world, target, out);
            }
            return;
        }
        // A spectator's click on a block is one Use Item On, and one on air is nothing
        // (measured).
        if self.game_mode == GAME_MODE_SPECTATOR {
            if let Some(hit) = &hit {
                out.push(Outgoing::Interact(
                    self.interactor.use_item_on_in(MAIN_HAND, hit),
                ));
            }
            return;
        }
        // Nothing at all happens on a block beyond the world border, not even with a bucket
        // (`click_use_1`, `click_bucket_1` in `1.21.11-border`).
        if hit.is_some_and(|hit| !v774_border::holds(&self.border, hit.pos)) {
            return;
        }
        let context = self.use_context(world);
        // Sneaking bypasses a block action only while either hand holds an item:
        // `sneak_door_empty` still opens the door, while `sneak_door_offhand_stone`
        // passes the empty main hand and places the offhand stone instead.
        let bypass_actions =
            self.player.crouching && (!self.held.is_empty() || !self.offhand.is_empty());
        for (hand, offhand) in [(MAIN_HAND, false), (OFF_HAND, true)] {
            let (stack, held) = if offhand {
                (&self.offhand, self.offhand_use)
            } else {
                (&self.held, self.held_use)
            };
            if let Some(hit) = &hit {
                let packet = self.interactor.use_item_on_in(hand, hit);
                let sequence = match &packet {
                    InteractionPacket::UseItemOn(packet) => packet.sequence,
                    _ => 0,
                };
                out.push(Outgoing::Interact(packet));
                match self.hit_use_result(world, hit, stack, bypass_actions) {
                    HitUseResult::Pass => {}
                    HitUseResult::Swing => {
                        let crystal = self.is_crystal(world, stack);
                        let placed = self.placed.get().is_some();
                        let bucket = self.bucket_of_snow(world, stack);
                        out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
                        if !bypass_actions && self.programs_at(world, hit.pos) {
                            let [x, y, z] = hit.pos;
                            let at = BlockPos { x, y, z };
                            self.command_target = Some(CommandTarget::Block(at));
                            return;
                        }
                        if crystal {
                            self.spend_on_block(offhand);
                        }
                        if self.placed.get().is_none() {
                            self.sound_on_block(world, hit, offhand, bypass_actions);
                        }
                        if let Some(used) = self.tool_use_on(world, hit, offhand, bypass_actions) {
                            self.tool_use = Some(used);
                        }
                        self.show_placed(sequence, offhand);
                        let clicked = self.clicked.take();
                        for cell in clicked.cells {
                            self.show_changed(cell, sequence);
                        }
                        match clicked.held {
                            HeldAfter::Same if placed || crystal => {}
                            HeldAfter::Same => self.held_on_block(offhand),
                            HeldAfter::OneLess => self.spend_on_block(offhand),
                            HeldAfter::HoneyBottle => self.fill_with_honey(world, offhand),
                        }
                        if let Some(bucket) = bucket {
                            self.leave(offhand, bucket);
                        }
                        return;
                    }
                    HitUseResult::Fail => {
                        if let Some((fire, used_up)) =
                            self.lighting(world, hit, offhand, bypass_actions)
                        {
                            out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
                            self.sound_on_block(world, hit, offhand, bypass_actions);
                            if used_up || self.player.abilities.instabuild {
                                self.spend_on_block(offhand);
                            }
                            self.show_changed(fire, sequence);
                        }
                        return;
                    }
                    HitUseResult::Consume => {
                        if held.action.starts(context) && !self.cooling_down(stack, world) {
                            self.start_use(offhand);
                            self.sound_of_start(world, offhand);
                        }
                        return;
                    }
                }
            }
            if self.use_in_air(world, offhand, hit.as_ref(), out) {
                return;
            }
        }
    }

    /// The bucket that powder snow leaves in the hand when it is placed (`fill_snow`).
    fn bucket_of_snow(&self, world: &impl CollisionWorld, stack: &Slot) -> Option<Slot> {
        self.placed.get()?;
        let lookups = &world.dig_world()?.world.registries;
        let snow =
            self.dig_data.item_name(stack.item_id, lookups)? == "minecraft:powder_snow_bucket";
        snow.then(|| self.dig_data.stack_of("minecraft:bucket", 1, lookups))
            .flatten()
    }

    fn is_crystal(&self, world: &impl CollisionWorld, stack: &Slot) -> bool {
        world.dig_world().is_some_and(|view| {
            self.dig_data
                .item_name(stack.item_id, &view.world.registries)
                == Some(END_CRYSTAL)
        })
    }

    /// An end crystal needs air above the clicked block and nobody in the two blocks there
    /// (Minecraft Wiki, End Crystal; `crystal`, `crystal_fit`).
    fn crystal_fits(&self, view: &WorldCollider<'_>, [x, y, z]: [i32; 3]) -> bool {
        let space = Aabb::new(
            f64::from(x),
            f64::from(y + 1),
            f64::from(z),
            f64::from(x + 1),
            f64::from(y + 3),
            f64::from(z + 1),
        );
        view.world
            .block(x, y + 1, z)
            .is_none_or(|above| above == mako_world_v774::AIR)
            && !self.player.aabb().intersects(&space)
            && !view.world.entities.iter().any(|entity| {
                let name = view.world.registries.entity_type_name(entity.kind);
                name.and_then(sizes::entity_size).is_some_and(|size| {
                    let [x, y, z] = self.place_of(entity);
                    Aabb::from_feet(x, y, z, size.width, size.height).intersects(&space)
                })
            })
    }

    /// Use Item for one hand, when neither a block nor an entity took its click. Whether the
    /// click is used up: the other hand does not try then.
    fn use_in_air(
        &mut self,
        world: &impl CollisionWorld,
        offhand: bool,
        on_block: Option<&BlockHit>,
        out: &mut Vec<Outgoing>,
    ) -> bool {
        let (stack, held, hand) = if offhand {
            (&self.offhand, self.offhand_use, OFF_HAND)
        } else {
            (&self.held, self.held_use, MAIN_HAND)
        };
        if stack.is_empty() {
            return false;
        }
        let packet = self
            .interactor
            .use_item_in(hand, self.player.yaw, self.player.pitch);
        let sequence = match &packet {
            InteractionPacket::UseItem(packet) => packet.sequence,
            _ => 0,
        };
        out.push(Outgoing::Interact(packet));
        if self.cooling_down(stack, world) {
            return false;
        }
        let name = world.dig_world().and_then(|view| {
            self.dig_data
                .item_name(stack.item_id, &view.world.registries)
        });
        let at_once = name.is_some_and(v774_item_use::works_at_once);
        let pours = on_block.is_some_and(|hit| self.may_use_on(world, stack, hit.pos))
            && name.is_some_and(v774_item_use::pours_fluid);
        let rocket = held.action == UseAction::Rocket && self.player.fall_flying;
        let used_up = name.is_some_and(v774_item_use::is_used_up);
        // An eye does nothing when it points at a frame that has one (`e08_frame`).
        let framed = on_block.is_some_and(|hit| self.is_eye_in_frame(world, stack, hit.pos));
        let put_on = world.dig_world().and_then(|view| {
            let lookups = &view.world.registries;
            WornOn::by_use(self.dig_data.item(stack, lookups), stack, lookups)
        });
        if name.is_some_and(|item| floats(item) && self.float_succeeds(world, stack, item)) {
            out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
            self.show_placed(sequence, offhand);
            return true;
        }
        let bucket = pours
            .then(|| {
                let lookups = &world.dig_world()?.world.registries;
                self.dig_data.stack_of("minecraft:bucket", 1, lookups)
            })
            .flatten();
        // Whatever works at once swings and leaves the other hand alone (`use_hold`, `mace_wind`,
        // `water_bucket_floor`).
        if let Some(hit) = on_block.filter(|_| pours) {
            self.sound_of_pouring(world, hit, offhand);
        }
        if at_once || pours || rocket {
            out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
            self.hand_motion.used(offhand);
            if used_up || pours {
                self.spend(offhand);
            } else if at_once {
                self.hand_motion.left_to_server();
            }
            // The empty bucket is in the hand at once (`use_water_match`).
            if let Some(bucket) = bucket {
                self.leave(offhand, bucket);
            }
            return true;
        }
        // Before a stack blocks attacks or a spear is lowered it is put on, and one that stays off
        // does neither (`1.21.11-wear-use`: `u14_other_use`, `u15_other_use_worn`).
        if let Some(on) = put_on {
            let Some(dropped) = self.put_on(world, offhand, on) else {
                // The server may know better what is worn (`u29_body`).
                self.hand_motion.left_to_server();
                return false;
            };
            if dropped {
                // The player threw the old piece before Use Item went out (`u25_full`).
                let swing = self.interactor.swing_in(MAIN_HAND);
                out.insert(out.len() - 1, Outgoing::Interact(swing));
            }
            out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
            self.hand_motion.used(offhand);
            return true;
        }
        // A loaded crossbow fires, without a swing and without a word to the other hand
        // (`1.21.11-crossbow-fire`), and comes up again from below (`1.21.11-hands-late`).
        if held.action == (UseAction::Crossbow { charged: true }) {
            self.hand_motion.used(offhand);
            return true;
        }
        // A brush works on blocks only (`air`, `wall_far`).
        let context = self.use_context(world);
        if held.action.starts(context) && held.tool != Some(HeldTool::Brush) && !framed {
            self.start_use(offhand);
            self.sound_of_start(world, offhand);
            if held.tool == Some(HeldTool::Bundle) {
                self.hand_motion.left_to_server();
                out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
            }
            return true;
        }
        let Some(filling) = self.filling(world, offhand) else {
            return false;
        };
        out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
        self.hand_motion.used(offhand);
        self.spend(offhand);
        self.leave(offhand, filling.full);
        self.read_use(world, offhand);
        if let Some(left) = filling.left {
            self.show_changed(left, sequence);
        }
        self.click_sounds.push(filling.sound);
        true
    }

    /// Whether `stack` holds ender eyes and the block at `at` is an end portal frame.
    fn is_eye_in_frame(&self, world: &impl CollisionWorld, stack: &Slot, at: [i32; 3]) -> bool {
        world.dig_world().is_some_and(|view| {
            let lookups = &view.world.registries;
            let block = self.block_now(&view, at);
            self.dig_data.item_name(stack.item_id, lookups) == Some("minecraft:ender_eye")
                && block.and_then(|state| view.registry.short_name(state))
                    == Some("end_portal_frame")
        })
    }

    /// Whether a click with `stack` puts it on the entity `target`.
    fn dresses(&self, world: &impl CollisionWorld, stack: &Slot, target: i32) -> bool {
        let Some(view) = world.dig_world() else {
            return false;
        };
        let lookups = &view.world.registries;
        let Some(wearer) = view.world.entities.get(target) else {
            return false;
        };
        let worn = self.dig_data.worn(stack, lookups);
        let name = lookups.entity_type_name(wearer.kind);
        worn.zip(name)
            .is_some_and(|(worn, name)| worn.dresses(name, wearer, lookups))
    }

    fn use_context(&self, world: &impl CollisionWorld) -> UseContext {
        UseContext {
            food_level: self.player.food_level,
            instabuild: self.player.abilities.instabuild || self.player.abilities.invulnerable,
            has_ammo: self.has_arrows(world),
            wet: self.is_wet(),
        }
    }

    /// The entity under the crosshair for a right click: its id and hit point relative to
    /// the entity position the server sends (feet for ordinary entities, the box center for
    /// item frames).
    fn entity_to_use(&self, world: &impl CollisionWorld, aim: Aim) -> Option<(i32, [f32; 3])> {
        let view = world.dig_world()?;
        let hit = aim.entity.filter(|_| !aim.too_far)?;
        if self.view.is_some() && !self.reaches(&hit.bounds) {
            return None;
        }
        let [x, y, z] = if hit.id == self.entity_id {
            self.player.position
        } else {
            self.place_of(view.world.entities.get(hit.id)?)
        };
        let (eye, look) = self.view_ray();
        let length = aim.block.as_ref().map_or(
            self.player
                .attributes
                .block_interaction_range
                .max(self.player.attributes.entity_interaction_range),
            |block| self.block_distance(block),
        );
        let start = std::array::from_fn(|axis| eye[axis] + look[axis] * aim.from);
        let point = entity_hit_point(start, look, length - aim.from, &hit.bounds);
        let location = [
            (point[0] - x) as f32,
            (point[1] - y) as f32,
            (point[2] - z) as f32,
        ];
        Some((hit.id, location))
    }

    /// The block an entity stands in.
    fn entity_block(&self, world: &impl CollisionWorld, id: i32) -> Option<[i32; 3]> {
        let view = world.dig_world()?;
        let place = self.place_of(view.world.entities.get(id)?);
        Some(place.map(|at| at.floor() as i32))
    }

    /// The own eyes are near enough to use what stands there. An attack from another entity's eyes
    /// has no such limit (`use_near_*`, `use_far_*` in `camera_more.json`).
    fn reaches(&self, bounds: &Aabb) -> bool {
        let [x, y, z] = self.player.position;
        let eye = [x, y + f64::from(self.player.eye_height()), z];
        let near = bounds.closest_point(eye[0], eye[1], eye[2]);
        let square: f64 = (0..3).map(|axis| (eye[axis] - near[axis]).powi(2)).sum();
        square <= self.player.attributes.entity_interaction_range.powi(2)
    }

    pub fn set_operator(&mut self, operator: bool) {
        self.operator = operator;
    }

    /// The command block or minecart whose screen the last click opens.
    pub fn take_command_target(&mut self) -> Option<CommandTarget> {
        self.command_target.take()
    }

    /// Only operators in creative mode get the screen of a command block (`12_rights` in
    /// `scenarios/1.21.11-screens-command-block`); for others it is a block like any.
    fn may_program(&self) -> bool {
        self.operator && self.player.abilities.instabuild
    }

    fn programs(&self, registry: &BlockRegistry, state: mako_world_v774::BlockState) -> bool {
        self.may_program()
            && registry
                .block_name(state)
                .is_some_and(|name| CommandBlockState::of(name, false).is_some())
    }

    fn programs_at(&self, world: &impl CollisionWorld, at: [i32; 3]) -> bool {
        world.dig_world().is_some_and(|view| {
            self.block_now(&view, at)
                .is_some_and(|state| self.programs(view.registry, state))
        })
    }

    /// Vanilla `startUseItem` on an entity: each hand in turn interacts with it, then uses
    /// its item, until one of them is consumed or starts a use.
    fn use_on_entity(
        &mut self,
        world: &impl CollisionWorld,
        (target, location): (i32, [f32; 3]),
        out: &mut Vec<Outgoing>,
    ) {
        let viewer = Viewer {
            entity_id: self.entity_id,
            uuid: self.uuid,
            sneaking: self.player.crouching,
            creative: self.player.abilities.instabuild,
            spectator: self.game_mode == GAME_MODE_SPECTATOR,
        };
        let target_state = world.dig_world().and_then(|view| {
            let entity = view.world.entities.get(target)?;
            let name = view.world.registries.entity_type_name(entity.kind)?;
            let max_health = self
                .dig_data
                .max_health_attribute
                .and_then(|id| entity.attributes.get(&id))
                .map(|health| attribute_value("max_health", health) as f32);
            Some((
                name,
                EntityUseState::from_entity(name, entity, max_health, viewer),
            ))
        });
        for (hand, offhand) in [(MAIN_HAND, false), (OFF_HAND, true)] {
            let held_slot = if offhand { &self.offhand } else { &self.held };
            let held_name = (!held_slot.is_empty())
                .then(|| {
                    world
                        .dig_world()
                        .and_then(|view| view.world.registries.item_name(held_slot.item_id))
                })
                .flatten();
            // The recorded answers are those of usual items. A saddle that lost its component, or has
            // another one, is like any item to a pig (`1.21.11-wear-use/u35_equip_pig`).
            let usual = world.dig_world().and_then(|view| {
                let item = self.dig_data.item(held_slot, &view.world.registries)?;
                Some(item.is_equippable)
            });
            let item = if usual == Some(true) && own_equippable(held_slot).is_some() {
                "changed"
            } else {
                held_item_key(held_name, held_slot, offhand)
            };
            let kind = target_state
                .as_ref()
                .map(|(name, state)| EntityUse::of_state(name, state, item))
                .unwrap_or(EntityUse::Pass);
            // The recorded answer is the one an operator in creative mode gets.
            let kind = match &target_state {
                Some((COMMAND_MINECART, _)) if !self.may_program() => EntityUse::Pass,
                _ => kind,
            };
            let dresses = kind == EntityUse::Pass && self.dresses(world, held_slot, target);
            let kind = if dresses {
                EntityUse::ConsumeSwing
            } else {
                kind
            };
            let (packets, consumed) =
                self.interactor
                    .use_on_entity(hand, target, location, self.player.crouching, kind);
            self.interact(packets, out);
            if consumed {
                if matches!(target_state, Some((COMMAND_MINECART, _))) {
                    self.command_target = Some(CommandTarget::Minecart(target));
                }
                if dresses || usual == Some(true) || kind == EntityUse::ConsumeAt {
                    self.hand_motion.left_to_server();
                }
                self.sound_on_entity(world, target, kind, offhand);
                return;
            }
            if !viewer.spectator && self.use_in_air(world, offhand, None, out) {
                return;
            }
        }
    }

    fn start_use(&mut self, offhand: bool) {
        self.hand_motion.used(offhand);
        self.using_offhand = offhand;
        self.using_id = if offhand {
            self.offhand.item_id
        } else {
            self.held.item_id
        };
        let held = self.active_use();
        self.item_user
            .start_blocking(held.effects, held.block_delay);
        self.player.use_effects = held.effects;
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

    pub fn select_slot(&mut self, slot: i16) {
        // A spectator's number keys and wheel do not move the hotbar selection.
        if self.dead || self.game_mode() == GAME_MODE_SPECTATOR {
            return;
        }
        let _ = self.interactor.select_slot(slot);
    }

    /// For replays that start with a slot the server already knows.
    pub fn settle_slot(&mut self, slot: i16) {
        self.select_slot(slot);
        self.sent_slot = self.selected_slot();
        self.named_slot = self.sent_slot;
    }

    /// Puts the held-slot packet at `at` in `out` when the server does not know the selection:
    /// the real client tells it before it uses an item or touches an entity.
    fn send_selected_before(&mut self, at: usize, out: &mut Vec<Outgoing>) {
        let slot = self.selected_slot();
        if std::mem::replace(&mut self.sent_slot, slot) != slot {
            let packet = InteractionPacket::HeldSlot(SetHeldSlot { slot });
            out.insert(at, Outgoing::Interact(packet));
        }
    }

    pub fn advance(
        &mut self,
        dt: f32,
        input: Input,
        world: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        self.broken.clear();
        let ticks = self.owed_ticks(dt);
        self.run_ticks(ticks, input, world, out);
    }

    /// The ticks to run after `dt` more seconds, for a caller that does something between them.
    pub fn owed_ticks(&mut self, dt: f32) -> u32 {
        if self.in_world {
            self.clock.advance(dt)
        } else {
            0
        }
    }

    /// Runs `ticks` of the player. What they break waits in `take_broken`.
    pub fn run_ticks(
        &mut self,
        ticks: u32,
        input: Input,
        world: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        if !self.in_world {
            return;
        }
        self.eyes_in_water = self.eye_in_water(world);
        // A dead player stays where it died, whatever keys go out. The physics tick and its packets
        // keep their usual cadence; the server ignores them.
        let input = if self.loading || self.dead && self.riding.is_some() {
            Input::default()
        } else {
            input
        };
        let boxes = std::mem::take(&mut self.vehicle_boxes);
        if let Some(view) = world.dig_world() {
            self.border = view.world.ui.border;
        }
        // What the keys placed and broke before the move is in the player's world for that move and
        // for the next ticks of this call; the owner of the world commits it afterwards.
        let cells = Arc::clone(&self.predicted_cells);
        for _ in 0..ticks {
            let shown = PredictedCells {
                world,
                cells: &cells,
            };
            let moving = WithBorder {
                world: &WithEntityBoxes {
                    world: &shown,
                    boxes: &boxes,
                },
                edges: self.border.edges(0.0),
            };
            if let Some(riding) = &mut self.riding {
                let [x, _, z] = riding.kind.position();
                riding.adrift = !world.is_loaded((x.floor() as i32) >> 4, (z.floor() as i32) >> 4);
            }
            self.tick(input, &shown, &moving, out);
            // The real client moves the border after the player (`grow_hold`).
            self.border.tick();
        }
        self.vehicle_boxes = boxes;
    }

    /// The end of a tick for the blocks pistons have under way, which push the player. The cells
    /// that changed join `changed`.
    pub fn advance_moving_blocks(
        &mut self,
        world: &mut World,
        registry: &BlockRegistry,
        table: &BlockPhysicsTable,
        changed: &mut Vec<[i32; 3]>,
    ) {
        // A vehicle is pushed, not who sits in it.
        let free = self.in_world && !self.loading && !self.removed && self.riding.is_none();
        let player = free.then_some(&mut self.player);
        mako_physics_v774::pistons::advance_moving_blocks(player, world, registry, table, changed);
    }

    /// The real client breaks a block in its own world the moment it sends the packet that
    /// breaks it (Stop Destroy Block, or Start Destroy Block for a creative or instant break)
    /// and keeps that guess until the server acknowledges the sequence number; a refusal
    /// puts the server's block back. The blocks that broke with the packets one tick `sent` join
    /// the predictions the owner of the world commits.
    fn predict_breaks(&mut self, world: &impl CollisionWorld, sent: &[Outgoing]) {
        if !sent.iter().any(|packet| {
            matches!(packet, Outgoing::Interact(InteractionPacket::Action(action))
                if action.status == 0 || action.status == 2)
        }) {
            return;
        }
        let digging = self.dig_progress().is_some();
        for (at, sequence) in v774_particles::broken_blocks_sequenced(sent, digging) {
            // Such a dig ends, but its block stays (`spectator_finish`, `mode_late`).
            if !self.may_break(world, at) {
                continue;
            }
            let view = world.dig_world();
            let broken = view.as_ref().and_then(|view| self.block_now(view, at));
            let replacement = view
                .and_then(|view| {
                    let state = broken?;
                    let name = &view.registry.block(state)?.short_name;
                    let properties = &view.registry.state(state)?.properties;
                    // Kelp, seagrass and waterlogged blocks leave their water behind
                    // (`1.21.11-dig-wet`).
                    holds_water(name, properties)
                        .then(|| view.registry.default_state("water"))
                        .flatten()
                })
                .unwrap_or(mako_world_v774::AIR);
            self.broken.extend(broken.map(|state| (at, state)));
            self.predicted_placements.push((replacement, at, sequence));
            self.predicted_cells.push((replacement, at));
        }
    }

    /// The blocks the last `advance` broke and what they were, for their sounds and particles.
    pub fn take_broken(&mut self) -> Vec<([i32; 3], mako_world_v774::BlockState)> {
        std::mem::take(&mut self.broken)
    }

    fn tick(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        self.world_ticks += 1;
        self.hud_ticks = self.hud_ticks.saturating_add(1);
        self.tick_fov();
        self.tick_distortion(world);
        self.dead_ticks = if self.dead {
            self.dead_ticks.saturating_add(1)
        } else {
            0
        };
        if self.dead_ticks > BODY_TICKS {
            // The real client stops moving a dead player once its body is taken away: no more
            // position packets until the respawn (`1.21.11-death-screen` traces).
            out.push(Outgoing::TickEnd(ClientTickEnd));
            return;
        }
        if self.removed || std::mem::take(&mut self.skips_tick) {
            self.player.sent.ticks_since_position += 1;
            out.push(Outgoing::TickEnd(ClientTickEnd));
            return;
        }
        if self.loading {
            // The real client does not move the player while the screen is up: its motion and
            // ground flag stay as the Respawn left them (`1.21.11-dimension` traces, motion 0.0
            // and off the ground until the tick the screen closes). A slot the server does not know
            // is told all the same (`state_rejoin` in `scenarios/1.21.11-network`).
            self.send_selected_before(out.len(), out);
            self.named_slot = self.sent_slot;
            self.ride_while_loading(input, moving, out);
            self.refresh_hands(world);
            self.move_hands();
            self.hand_motion.new_player();
            out.push(Outgoing::TickEnd(ClientTickEnd));
            return;
        }
        self.play_tick(input, world, moving, out);
    }

    /// The entity the camera sits in; `None` puts it back into the player.
    pub fn set_watched(&mut self, view: Option<Watched>) {
        self.player.watched_eye = view.as_ref().map(|view| view.eye);
        self.view = view;
    }

    /// The eased height of the camera above the feet of what it sits in.
    pub fn camera_height(&self) -> f32 {
        self.player.camera_eye_height_at(self.tick_fraction())
    }

    /// The debug charts on screen: the server's tick times (F3+2) and the ping (F3+3).
    pub fn set_charts(&mut self, tick_times: bool, ping: bool) {
        self.charts = (tick_times, ping);
    }

    /// The real client asks for the tick times once, on the first tick with the chart, and says when
    /// it is gone. With the ping chart it sends a ping every tick, before it moves (oracle run
    /// 52142511949, scenarios `ping` and `f3_ping`).
    fn tick_charts(&mut self, out: &mut Vec<Outgoing>) {
        let (tick_times, ping) = self.charts;
        if ping {
            out.push(Outgoing::PingRequest(PingRequest {
                payload: clock_millis(),
            }));
        }
        if std::mem::replace(&mut self.tick_times_asked, tick_times) != tick_times {
            out.push(Outgoing::TickTimes(tick_times));
        }
    }

    fn play_tick(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        self.sleep_tick();
        self.tick_charts(out);
        // A change made by the wheel, by a key in the last tick or by the server goes out here, at
        // the start of the tick (`1.21.11-held-key`, `1.21.11-held-slot`, `1.21.11-wheel`).
        self.send_selected_before(out.len(), out);
        self.named_slot = self.sent_slot;
        let before = out.len();
        self.handle_keys(world, moving, out);
        self.predict_breaks(world, &out[before..]);
        self.stop_changed_use();
        self.stop_brushing(world);
        let held_ticks = self.item_user.use_ticks();
        if self.item_user.is_using() {
            let held = self.active_use();
            // A bundle loses what it holds and never itself (`bundle_taken`).
            if held.tool != Some(HeldTool::Bundle) {
                self.hand_motion.allow_shrink();
            }
            if held.tool == Some(HeldTool::Brush)
                && brush_stroke_due(held_ticks)
                && let Some(hit) = self.crosshair_hit(world)
            {
                self.brush_strokes.push(BrushStroke {
                    hit,
                    yaw: self.player.yaw,
                    left_arm: self.using_offhand != self.left_handed,
                });
                self.sound_of_brush(world, hit.pos);
            }
            if matches!(held.action, UseAction::Consume { .. })
                && v774_motion_sounds::consume_due(held.consume_ticks, held_ticks)
            {
                if !held.drink {
                    let eye = self.eye();
                    let slot = if self.using_offhand {
                        &self.offhand
                    } else {
                        &self.held
                    };
                    self.eat_crumbs.push(EatCrumbs {
                        eye: [eye.x, eye.y, eye.z],
                        yaw: self.player.yaw,
                        pitch: self.player.pitch,
                        // The tick the meal ends throws 16 pieces, every other bite 5.
                        count: if held_ticks >= held.consume_ticks {
                            16
                        } else {
                            5
                        },
                        item_id: slot.item_id,
                    });
                }
                if !self.sound_of_bite(world, held.drink) {
                    self.motion_sounds.push(MotionSound {
                        kind: MotionKind::Consume { drink: held.drink },
                        at: self.player.position,
                        probe: self.player.position,
                        tick: self.tick_count,
                    });
                }
            }
        }
        let input = Input {
            using_item: self.item_user.is_using(),
            ..input
        };
        self.last_keys = rider_keys(input);
        self.count_effects_down();
        self.sight.tick(
            self.effect_left("minecraft:blindness"),
            self.effect_left("minecraft:darkness"),
            self.eyes_in_water,
        );
        self.previous = self.player.position;
        // The bob reads the motion, the ground flag and the pose the tick started with, not the
        // ones it ends with (`view_bob_1211`: the real client's amount lags the walk by one tick).
        self.player.start_motion = self.player.velocity;
        let (start_ground, start_swimming) = (self.player.on_ground, self.player.swimming);
        self.own_teleport.step(&mut self.player);
        if self.riding.is_some() {
            self.ride_tick(input, world, moving, out);
        } else {
            self.hands_busy = false;
            for waiting in &mut self.waiting {
                waiting.tick(world);
            }
            self.walk_tick(input, world, moving, out);
        }
        let [x, _, z] = self.player.position;
        let [from_x, _, from_z] = self.previous;
        let [start_vx, _, start_vz] = self.player.start_motion;
        self.view_bob.tick(BobTick {
            moved: (x - from_x).hypot(z - from_z),
            speed: start_vx.hypot(start_vz),
            on_ground: start_ground,
            swimming: start_swimming,
            dead: self.dead,
            riding: self.riding.is_some(),
        });
        self.follow_others(world);
        // By id, also when one with a lower id came into view later (`order_a`, `order_ab`).
        self.pushing.sort_unstable();
        self.push_apart(world);
    }

    /// A boat or a passive seat moves with its rider also behind the loading screen, but only the
    /// paddles of the boat go out (`boarding.json` in `scenarios/1.21.11-network`; a steered horse
    /// was not recorded).
    fn ride_while_loading(
        &mut self,
        input: Input,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        let Some(riding) = self.riding.as_mut().filter(|riding| !riding.adrift) else {
            return;
        };
        match &mut riding.kind {
            RideKind::Boat(boat) => {
                out.push(Outgoing::SteerBoat(boat.tick(moving)));
                boat.set_keys(input);
                self.player.position = boat.rider_position();
            }
            RideKind::Passive(ride) => self.player.position = ride.tick(moving),
            RideKind::Mount(_) => {}
        }
    }

    /// A tick on a vehicle. A steered boat moves first and sends its paddles; the rider sends
    /// its keys and look and turns with the boat; then the boat's new place goes out. No
    /// sprint commands go out while riding a passive seat; a steered boat reports a sprint change right after its place.
    fn ride_tick(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        let Some(riding) = &mut self.riding else {
            return;
        };
        self.hands_busy = false;
        if std::mem::take(&mut riding.answer_teleport) {
            let answer = match &riding.kind {
                RideKind::Boat(boat) => Some(boat.move_packet()),
                RideKind::Mount(ride) => Some(ride.mount.move_packet()),
                RideKind::Passive(_) => None,
            };
            out.extend(answer.map(Outgoing::MoveVehicle));
        }
        if riding.adrift {
            out.push(Outgoing::TickEnd(ClientTickEnd));
            return;
        }
        let (tick, vehicle_move) = match &mut riding.kind {
            RideKind::Boat(boat) => {
                self.hands_busy = input.forward || input.backward || input.left || input.right;
                out.push(Outgoing::SteerBoat(boat.tick(moving)));
                let seat = boat.rider_position();
                let tick = self
                    .player
                    .ride(input, seat, boat.keeps_rider_dry(), moving);
                self.player.yaw = turn_with_boat(self.player.yaw, boat);
                boat.set_keys(input);
                (tick, Some(boat.move_packet()))
            }
            RideKind::Mount(ride) => {
                ride.mount.tick(moving, self.player.yaw, self.player.pitch);
                let power = ride.charge.tick(input.jump, ride.mount.can_jump());
                let seat = ride.rider_position();
                let tick = self.player.ride(input, seat, false, moving);
                // A charged jump is let go: the percentage goes to the server before the
                // keys. A camel that is still resting from its dash sends nothing.
                if let Some(power) = power
                    && ride.mount.kind.jumps()
                {
                    let sends = if ride.mount.can_jump() {
                        ride.mount.rider_jumped(power);
                        true
                    } else {
                        ride.mount.kind == MountKind::Horse
                    };
                    if sends {
                        out.push(Outgoing::PlayerCommand(PlayerCommand {
                            entity_id: self.entity_id,
                            action: mako_physics_v774::mount::COMMAND_START_RIDING_JUMP,
                            jump_boost: power,
                        }));
                    }
                }
                let packet = ride.mount.move_packet();
                ride.mount.set_keys(rider_keys(input));
                let tapped = self.player.tap_forward(input, false);
                ride.sprint = ride.mount.kind == MountKind::Camel
                    && input.forward
                    && !input.backward
                    && (ride.sprint || input.sprint || tapped);
                ride.mount.sprinting = ride.sprint;
                self.player.set_sprinting(ride.sprint);
                (tick, Some(packet))
            }
            RideKind::Passive(ride) => {
                let seat = ride.tick(moving);
                let tick = self.player.ride(input, seat, false, moving);
                if let Some(yaw) = ride.boat_yaw() {
                    self.player.yaw = clamp_to_boat(self.player.yaw, yaw);
                }
                (tick, None)
            }
        };
        self.after_move(world);
        self.empty_bundle(out);
        if let Some(packet) = tick.input_packet {
            out.push(Outgoing::Input(packet));
        }
        out.push(Outgoing::Move(MovePacket::Rot(tick.look)));
        if let Some(packet) = vehicle_move {
            out.push(Outgoing::MoveVehicle(packet));
            self.send_sprint_change(out);
        }
        out.push(Outgoing::TickEnd(tick.client_tick_end));
    }

    fn after_move(&mut self, world: &impl CollisionWorld) {
        self.item_user.tick();
        self.cooldowns.tick();
        self.interactor.tick_attack();
        self.track_held_item(world);
        self.interactor
            .set_attack_speed(self.player.attributes.attack_speed);
        self.move_hands();
    }

    fn move_hands(&mut self) {
        self.hand_motion.tick(HandTick {
            yaw: self.player.yaw,
            pitch: self.player.pitch,
            main: &self.held,
            off: &self.offhand,
            attack_speed: self.player.attributes.attack_speed as f32,
            hands_busy: self.hands_busy,
            attacks: self.interactor.attacks(),
            selected: self.selected_slot(),
            stabs: self.held_use.spear.is_some(),
        });
    }

    fn walk_tick(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        // In bed the physics go on, without the keys.
        let input = if self.bed.is_some() {
            Input::default()
        } else {
            input
        };
        self.player.spectator = self.game_mode == GAME_MODE_SPECTATOR;
        self.player.no_clip = self.listed_spectator;
        let tick = self
            .player
            .tick_pushed(input, moving, &[], &self.spin_targets);
        self.report_flight(out);
        self.track_motion_sounds(world, tick.fall_damage);
        for _ in 0..self.rockets {
            self.player.apply_rocket_boost();
        }
        self.after_move(world);
        self.empty_bundle(out);
        // Vanilla sends the glide start from inside the update, before the input packet.
        if tick.start_gliding {
            out.push(Outgoing::PlayerCommand(PlayerCommand {
                entity_id: self.entity_id,
                action: COMMAND_START_FALL_FLYING,
                jump_boost: 0,
            }));
        }
        if let Some(packet) = tick.input_packet {
            out.push(Outgoing::Input(packet));
        }
        // Vanilla reports a sprint change with a Player Command right before
        // the movement packet of the same tick.
        self.send_sprint_change(out);
        if let Some(packet) = tick.move_packet {
            out.push(Outgoing::Move(packet));
        }
        out.push(Outgoing::TickEnd(tick.client_tick_end));
    }

    fn track_motion_sounds(&mut self, world: &impl CollisionWorld, fall_damage: f32) {
        self.tick_count += 1;
        let player = &self.player;
        let position = player.position;
        let [x, y, z] = [position[0], position[1], position[2]];
        let (bx, bz) = (x.floor() as i32, z.floor() as i32);
        let support_air =
            world.block_physics(bx, (y - 1e-5).floor() as i32, bz).kind == BlockKind::Air;
        let motion = Motion {
            moved: [0, 1, 2].map(|axis| position[axis] - self.previous[axis]),
            velocity: player.move_velocity,
            on_ground: player.on_ground,
            climbing: player.on_climbable,
            sneaking: player.crouching,
            swimming: player.swimming,
            in_water: player.in_water,
            flying: player.abilities.flying,
            spectator: self.game_mode == GAME_MODE_SPECTATOR,
            may_fly: player.abilities.may_fly,
            support_air,
            on_rails: world.dig_world().is_some_and(|view| {
                view.world
                    .block(bx, y.floor() as i32, bz)
                    .and_then(|state| view.registry.short_name(state))
                    .is_some_and(|name| name.ends_with("rail"))
            }),
            fall_damage,
        };
        self.steps.tick(&motion, &mut self.motion_scratch);
        let on_honey =
            world.block_physics(bx, (y - 0.2).floor() as i32, bz).kind == BlockKind::Honey;
        if on_honey && player.on_ground && motion.moved[1] < 0.0 && !player.in_water {
            self.motion_scratch.push(MotionKind::Honey { chance: 1.0 });
        } else if player.honey_slide {
            self.motion_scratch.push(MotionKind::Honey {
                chance: v774_motion_sounds::HONEY_SLIDE_CHANCE,
            });
        }
        let probe = if self.motion_scratch.is_empty() {
            position
        } else {
            v774_motion_sounds::feet_probe(world, position, self.previous)
        };
        for kind in self.motion_scratch.drain(..) {
            self.motion_sounds.push(MotionSound {
                kind,
                at: position,
                probe,
                tick: self.tick_count,
            });
        }
    }

    /// The movement sounds the ticks since the last call made.
    /// Puts the blocks placed since the last call into `world` now, as the real client does
    /// while it waits for the server, and returns the cells that changed.
    pub fn commit_predicted_placements(&mut self, world: &mut World) -> Vec<[i32; 3]> {
        self.commit_spent(world);
        self.predicted_cells.clear();
        let mut changed = Vec::new();
        for (state, at, sequence) in self.predicted_placements.drain(..) {
            self.block_predictions.predict(world, at, state, sequence);
            changed.push(at);
        }
        changed
    }

    /// Drops the placements waiting to be shown and returns how many there were, for replays
    /// that keep their own world.
    pub fn take_predicted_placement_count(&mut self) -> usize {
        self.spent.clear();
        let count = self.predicted_placements.len();
        self.predicted_placements.clear();
        self.predicted_cells.clear();
        count
    }

    /// Whether a server block update is held back because that cell has a prediction waiting
    /// for its acknowledgement; the update is applied when the acknowledgement arrives.
    pub fn hold_block_update(&mut self, at: [i32; 3], state: mako_world_v774::BlockState) -> bool {
        self.block_predictions.hold(at, state)
    }

    /// Several blocks of a section at once; those with a prediction are held back like the ones of
    /// a single update. Returns how many blocks the packet names.
    pub fn apply_section_update(
        &mut self,
        world: &mut World,
        update: &SectionBlocksUpdate,
    ) -> usize {
        world.apply_section_blocks_update_unless(update, |at, state| {
            self.block_predictions.hold(at, state)
        })
    }

    /// The server acknowledged block changes up to `sequence`: predicted cells take the
    /// server's last known state. Returns the cells that changed.
    pub fn acknowledge_block_changes(&mut self, world: &mut World, sequence: i32) -> Vec<[i32; 3]> {
        self.block_predictions.acknowledge(world, sequence)
    }

    /// What a right click does with `slot`, for the hands of others.
    pub fn use_of(&self, slot: &Slot, lookups: &RegistryLookups) -> HeldUse {
        self.dig_data.held_use(slot, lookups)
    }

    pub fn drain_brush_strokes(&mut self) -> std::vec::Drain<'_, BrushStroke> {
        self.brush_strokes.drain(..)
    }

    pub fn drain_eat_crumbs(&mut self) -> std::vec::Drain<'_, EatCrumbs> {
        self.eat_crumbs.drain(..)
    }

    pub fn drain_motion_sounds(&mut self) -> std::vec::Drain<'_, MotionSound> {
        self.motion_sounds.drain(..)
    }

    fn send_sprint_change(&mut self, out: &mut Vec<Outgoing>) {
        if let Some(start) =
            mako_physics_v774::sprint_change(&mut self.sent_sprinting, self.player.sprinting)
        {
            out.push(Outgoing::PlayerCommand(PlayerCommand {
                entity_id: self.entity_id,
                action: if start {
                    COMMAND_START_SPRINTING
                } else {
                    COMMAND_STOP_SPRINTING
                },
                jump_boost: 0,
            }));
        }
    }

    /// In water or in the rain, which a Riptide trident needs.
    fn is_wet(&self) -> bool {
        self.player.in_water || self.in_rain
    }

    /// Whether rain falls on the player now, worked out by the game from the weather, the
    /// biome and the sky above.
    /// The Main Hand setting.
    pub fn set_left_handed(&mut self, left: bool) {
        self.left_handed = left;
    }

    pub fn set_in_rain(&mut self, raining: bool) {
        self.in_rain = raining;
    }

    /// The held trident has Riptide, so the game needs to check for rain.
    pub fn holds_riptide(&self) -> bool {
        matches!(self.held_use.action, UseAction::Trident { riptide, .. } if riptide > 0)
    }

    /// The server hears about a flight the double jump toggled or the landing ended (the
    /// recorded 1.21.11 client clears the flag on the tick of the landing).
    fn report_flight(&mut self, out: &mut Vec<Outgoing>) {
        let player = &self.player;
        if player.flight_toggled {
            let flying = player.abilities.flying || player.flight_landed;
            out.push(Outgoing::Abilities(PlayerAbilities {
                flags: if flying { ABILITY_FLYING } else { 0 },
            }));
        }
        if player.flight_landed {
            out.push(Outgoing::Abilities(PlayerAbilities { flags: 0 }));
        }
    }
}

/// The flying speed after `notches` of the wheel: 0.005 a notch, from 0 to 0.2 (measured).
pub fn scrolled_flying_speed(speed: f32, notches: i32) -> f32 {
    (speed + notches as f32 * 0.005).clamp(0.0, 0.2)
}

/// Blocks with a screen of their own, as the real client's spectator crosshair shows them.
fn spectator_opens_block(name: &str, has_book: Option<&str>) -> bool {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    (name == "lectern" && has_book == Some("true"))
        || name.ends_with("shulker_box")
        || name.ends_with("copper_chest")
        || name.ends_with("anvil")
        || matches!(
            name,
            "chest"
                | "trapped_chest"
                | "barrel"
                | "furnace"
                | "blast_furnace"
                | "smoker"
                | "dispenser"
                | "dropper"
                | "hopper"
                | "brewing_stand"
                | "beacon"
                | "crafter"
                | "crafting_table"
                | "stonecutter"
                | "loom"
                | "grindstone"
                | "cartography_table"
                | "smithing_table"
                | "enchanting_table"
        )
}

/// Entities that are containers.
fn spectator_opens_entity(name: &str) -> bool {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    matches!(name, "chest_minecart" | "hopper_minecart")
        || name.ends_with("_chest_boat")
        || name.ends_with("_chest_raft")
}

/// A block and the place it was put in this tick.
type PlacedCell = (mako_world_v774::BlockState, [i32; 3]);

/// The placements the owner of the world has not committed yet.
#[derive(Debug, Default)]
struct PlacedCells {
    /// Whether `cells` holds any, so that looking into the usual empty list takes no lock.
    any: AtomicBool,
    cells: Mutex<Vec<PlacedCell>>,
}

impl PlacedCells {
    fn push(&self, cell: PlacedCell) {
        if let Ok(mut cells) = self.cells.lock() {
            cells.push(cell);
            self.any.store(true, Ordering::Relaxed);
        }
    }

    fn clear(&self) {
        if let Ok(mut cells) = self.cells.lock() {
            cells.clear();
            self.any.store(false, Ordering::Relaxed);
        }
    }

    fn at(&self, place: [i32; 3]) -> Option<mako_world_v774::BlockState> {
        if !self.any.load(Ordering::Relaxed) {
            return None;
        }
        let cells = self.cells.lock().ok()?;
        let last = cells.iter().rev().find(|(_, at)| *at == place)?;
        Some(last.0)
    }
}

/// `world` with the blocks in `cells`: placements the player made that the owner of the world has
/// not committed yet. They have their own shape for the move of the same tick
/// (`1.21.11-place-tick`).
struct PredictedCells<'a, W> {
    world: &'a W,
    cells: &'a PlacedCells,
}

impl<W: CollisionWorld> PredictedCells<'_, W> {
    /// The block placed at this place in the tick and the world that knows its shape.
    fn placed(
        &self,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<(mako_world_v774::BlockState, WorldCollider<'_>)> {
        let state = self.cells.at([x, y, z])?;
        Some((state, self.world.dig_world()?))
    }
}

impl<W: CollisionWorld> CollisionWorld for PredictedCells<'_, W> {
    fn border_walls(&self, body: &Aabb, motion: [f64; 3], out: &mut Vec<Aabb>) {
        self.world.border_walls(body, motion, out);
    }

    fn block_physics(&self, x: i32, y: i32, z: i32) -> mako_physics_v774::BlockPhysics {
        match self.placed(x, y, z) {
            Some((state, view)) => view.physics_of(state),
            None => self.world.block_physics(x, y, z),
        }
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        match self.placed(x, y, z) {
            Some((state, view)) => push_block_boxes(view.physics_of(state), x, y, z, out),
            None => self.world.block_boxes(x, y, z, out),
        }
    }

    fn boxes_of(
        &self,
        physics: mako_physics_v774::BlockPhysics,
        x: i32,
        y: i32,
        z: i32,
        out: &mut Vec<Aabb>,
    ) {
        match self.placed(x, y, z) {
            Some((state, view)) => push_block_boxes(view.physics_of(state), x, y, z, out),
            None => self.world.boxes_of(physics, x, y, z, out),
        }
    }

    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        match self.placed(x, y, z) {
            Some((state, view)) => view.push_outline_of(state, [x, y, z], out),
            None => self.world.pick_boxes(x, y, z, out),
        }
    }

    fn suffocates(&self, x: i32, y: i32, z: i32) -> bool {
        match self.placed(x, y, z) {
            Some((state, view)) => view.state_suffocates(state),
            None => self.world.suffocates(x, y, z),
        }
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.is_loaded(chunk_x, chunk_z)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> mako_physics_v774::collision::FluidState {
        match self.placed(x, y, z) {
            Some((state, view)) => view.fluid_of(state),
            None => self.world.fluid_state(x, y, z),
        }
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> mako_physics_v774::collision::FluidState {
        match self.placed(x, y, z) {
            Some(_) => mako_physics_v774::collision::FluidState::NONE,
            None => self.world.lava_state(x, y, z),
        }
    }

    fn dig_world(&self) -> Option<WorldCollider<'_>> {
        self.world.dig_world()
    }
}

/// Blocks the client placed and shows before the server answers. Each stays until the
/// server acknowledges its sequence number; block updates for the cell that arrive meanwhile
/// are remembered and applied then, so a rejection with or without a block update leaves the
/// server's last known state.
#[derive(Debug, Default)]
struct BlockPredictions {
    pending: Vec<PendingBlock>,
}

#[derive(Debug)]
struct PendingBlock {
    at: [i32; 3],
    sequence: i32,
    /// What the cell held before the prediction.
    before: mako_world_v774::BlockState,
    /// The server's last state for the cell since the prediction, if it sent one.
    server: Option<mako_world_v774::BlockState>,
}

impl BlockPredictions {
    fn predict(
        &mut self,
        world: &mut World,
        at: [i32; 3],
        state: mako_world_v774::BlockState,
        sequence: i32,
    ) {
        let before = world
            .block(at[0], at[1], at[2])
            .unwrap_or(mako_world_v774::AIR);
        self.pending.push(PendingBlock {
            at,
            sequence,
            before,
            server: None,
        });
        world.set_block(at[0], at[1], at[2], state);
    }

    fn hold(&mut self, at: [i32; 3], state: mako_world_v774::BlockState) -> bool {
        let mut held = false;
        for entry in self.pending.iter_mut().filter(|entry| entry.at == at) {
            entry.server = Some(state);
            held = true;
        }
        held
    }

    fn acknowledge(&mut self, world: &mut World, sequence: i32) -> Vec<[i32; 3]> {
        let mut changed = Vec::new();
        let mut index = 0;
        while index < self.pending.len() {
            if self.pending[index].sequence > sequence {
                index += 1;
                continue;
            }
            let entry = self.pending.remove(index);
            // A later prediction for the same cell is still waiting and keeps the cell.
            if self.pending.iter().any(|other| other.at == entry.at) {
                if let Some(other) = self.pending.iter_mut().find(|other| other.at == entry.at) {
                    other.before = entry.server.unwrap_or(other.before);
                }
                continue;
            }
            let state = entry.server.unwrap_or(entry.before);
            world.set_block(entry.at[0], entry.at[1], entry.at[2], state);
            changed.push(entry.at);
        }
        changed
    }
}

/// The world the client has drawn, seen by the placement rules.
struct ClientPlacementWorld<'a, 'w> {
    player: &'a LocalPlayer,
    view: &'a WorldCollider<'w>,
}

impl mako_integrated_server::v774::PlacementWorld for ClientPlacementWorld<'_, '_> {
    fn block(&mut self, x: i32, y: i32, z: i32) -> Option<mako_world_v774::BlockState> {
        self.player.block_now(self.view, [x, y, z])
    }
}

/// The top of a bell's body in its shape. A hit at 0.81234 of the cell rings it, one at 0.81255 does
/// not (`1.21.11-bell-items/bell_edge`, run 53218969163).
const BELL_BODY_TOP: f64 = 13.0 / 16.0;

/// Shelves and the chiseled bookshelf react on their front face only, a bell where it can swing.
fn front_only(
    registry: &mako_world_v774::BlockRegistry,
    state: mako_world_v774::BlockState,
) -> bool {
    registry.short_name(state).is_some_and(|name| {
        name.ends_with("_shelf") || name == "chiseled_bookshelf" || name == "bell"
    })
}

fn faces_front(
    registry: &mako_world_v774::BlockRegistry,
    state: mako_world_v774::BlockState,
    face: Dir,
    height: f64,
) -> bool {
    if registry.short_name(state) == Some("bell") {
        let along_x = matches!(registry.property(state, "facing"), Some("east" | "west"));
        let side_x = matches!(face, Dir::East | Dir::West);
        return !matches!(face, Dir::Up | Dir::Down)
            && height <= BELL_BODY_TOP
            && match registry.property(state, "attachment") {
                Some("floor") => side_x == along_x,
                Some("ceiling") => true,
                _ => side_x != along_x,
            };
    }
    if !front_only(registry, state) {
        return true;
    }
    let face = match face {
        Dir::North => "north",
        Dir::South => "south",
        Dir::West => "west",
        Dir::East => "east",
        Dir::Up => "up",
        Dir::Down => "down",
    };
    registry.property(state, "facing") == Some(face)
}

#[cfg(test)]
mod tests {
    use mako_physics_v774::dig::DESTROY_DELAY_TICKS;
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
    fn honeycomb_and_axe_clicks_name_what_they_did() {
        assert_eq!(tool_use("minecraft:honeycomb", "copper_block"), Some(3003));
        assert_eq!(
            tool_use("minecraft:iron_axe", "waxed_oxidized_copper"),
            Some(3004)
        );
        assert_eq!(
            tool_use("minecraft:iron_axe", "oxidized_copper"),
            Some(3005)
        );
        assert_eq!(tool_use("minecraft:iron_axe", "oak_log"), None);
        assert_eq!(tool_use("minecraft:iron_pickaxe", "oxidized_copper"), None);
    }

    #[test]
    fn the_sleepers_darkness_grows_for_100_ticks_and_fades_in_10() {
        let mut player = LocalPlayer::new();
        player.bed = Some([0, 4, 1]);
        for _ in 0..10 {
            player.sleep_tick();
        }
        assert_eq!(player.sleep_darkness(), 22);
        for _ in 0..200 {
            player.sleep_tick();
        }
        assert_eq!(player.sleep_darkness(), 220);
        player.bed = None;
        player.sleep_tick();
        assert_eq!(player.sleep_darkness(), 198);
        for _ in 0..9 {
            player.sleep_tick();
        }
        assert_eq!(player.sleep_darkness(), 0);
    }

    #[test]
    fn a_spectator_crosshair_needs_something_to_open() {
        // What the real 1.21.11 client showed and hid (scenarios `1.21.11-shots-spectator`);
        // the stonecutter there was below the view ray.
        let opens = |block: &str| spectator_opens_block(&format!("minecraft:{block}"), None);
        for block in [
            "anvil",
            "barrel",
            "beacon",
            "blast_furnace",
            "brewing_stand",
            "cartography_table",
            "chest",
            "crafter",
            "crafting_table",
            "dispenser",
            "dropper",
            "enchanting_table",
            "furnace",
            "grindstone",
            "hopper",
            "loom",
            "shulker_box",
            "smithing_table",
            "smoker",
            "trapped_chest",
        ] {
            assert!(opens(block), "{block}");
        }
        for block in [
            "stone",
            "jukebox",
            "note_block",
            "ender_chest",
            "lectern",
            "oak_sign",
            "spawner",
            "bell",
            "cauldron",
            "composter",
            "chiseled_bookshelf",
            "decorated_pot",
        ] {
            assert!(!opens(block), "{block}");
        }
        assert!(spectator_opens_block("minecraft:lectern", Some("true")));
        for entity in ["chest_minecart", "hopper_minecart", "oak_chest_boat"] {
            assert!(
                spectator_opens_entity(&format!("minecraft:{entity}")),
                "{entity}"
            );
        }
        for entity in [
            "cow",
            "villager",
            "armor_stand",
            "end_crystal",
            "oak_boat",
            "minecart",
            "tnt_minecart",
        ] {
            assert!(
                !spectator_opens_entity(&format!("minecraft:{entity}")),
                "{entity}"
            );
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
        assert!(teams_collide(Some(&others), Some(&others)));
        assert!(!teams_collide(Some(&others), Some(&always)));
        assert!(!teams_collide(Some(&others), None));
        assert!(!teams_collide(Some(&own), Some(&own)));
        assert!(teams_collide(Some(&own), None));
        assert!(teams_collide(Some(&always), Some(&own)));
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
    fn calls_of_one_tick_run_exactly_one_tick_each_even_after_a_teleport() {
        let (mut local, mut out) = joined();
        let flat = world();
        for round in 0..3 {
            let before = local.ticks_and_clock().0;
            for _ in 0..1000 {
                local.advance(0.05, Input::default(), &flat, &mut out);
            }
            assert_eq!(local.ticks_and_clock().0 - before, 1000, "round {round}");
            out.clear();
            // A teleport in between does not leave the clock off by a hair.
            local.apply_position(&sync([0.5, 64.0, 0.5]), &mut out);
        }
        // Shorter and longer frames add up as well: 3 x 16.667 ms is one tick.
        let before = local.ticks_and_clock().0;
        for _ in 0..3000 {
            local.advance(0.016_667, Input::default(), &flat, &mut out);
        }
        let ran = local.ticks_and_clock().0 - before;
        assert!((ran as i64 - 1000).abs() <= 1, "ran {ran}");
    }

    #[test]
    fn a_ping_after_a_teleport_is_answered_after_the_echo() {
        let (mut local, mut out) = joined();
        local.apply_event(&PlayEvent::Ping(31), &mut out);
        assert!(matches!(out[0], Outgoing::ConfirmTeleport(_)));
        assert!(matches!(out[1], Outgoing::Move(MovePacket::PosRot(_))));
        assert_eq!(out[2], Outgoing::Pong(Pong { id: 31 }));
    }

    #[test]
    fn teleport_answers_with_a_confirmation_and_a_position_packet() {
        let (local, out) = joined();
        assert!(local.is_positioned());
        assert_eq!(
            out,
            [
                Outgoing::ConfirmTeleport(ConfirmTeleport { teleport_id: 7 }),
                Outgoing::Move(MovePacket::PosRot(MovePlayerPosRot {
                    x: 0.5,
                    y: 64.0,
                    z: 0.5,
                    yaw: 90.0,
                    pitch: 10.0,
                    flags: 0,
                }))
            ]
        );
    }

    #[test]
    fn a_steered_boat_sends_paddles_look_and_its_place_in_vanilla_order() {
        let (mut local, _) = joined();
        local.update_mount(Some(Mount {
            id: 9,
            name: "minecraft:oak_boat",
            position: [0.5, 64.0, 0.5],
            yaw: 0.0,
            steers: true,
            drive: None,
            velocity: [0.0; 3],
            motions: 0,
            on_ground: false,
            age: 0,
            no_gravity: false,
            vanishes: false,
            pitch: 0.0,
            head_yaw: 0.0,
            shown: None,
            pose: None,
            standing: false,
            places: 0,
            teleports: 0,
            seatings: 0,
            index: 0,
            count: 1,
            flight: None,
        }));
        assert!(local.is_riding());
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        let mut out = Vec::new();
        local.advance(TICK_SECONDS, forward, &world(), &mut out);
        let kinds: Vec<&str> = out
            .iter()
            .map(|packet| match packet {
                Outgoing::SteerBoat(_) => "paddle",
                Outgoing::Input(_) => "input",
                Outgoing::Move(MovePacket::Rot(_)) => "look",
                Outgoing::MoveVehicle(_) => "steer",
                Outgoing::TickEnd(_) => "end",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["paddle", "input", "look", "steer", "end"]);
        // The paddles use last tick's keys; the rider sits 0.4125 below the boat's feet.
        assert!(matches!(
            out[0],
            Outgoing::SteerBoat(SteerBoat {
                left_paddle: false,
                right_paddle: false
            })
        ));
        let (id, boat, _) = local.controlled_vehicle().expect("steered boat");
        assert_eq!(id, 9);
        assert!((local.position()[1] - (boat[1] - 0.4125)).abs() < 1e-9);
        local.update_mount(None);
        assert!(!local.is_riding());
    }

    fn boat_mount(steers: bool) -> Mount<'static> {
        Mount {
            id: 9,
            name: "minecraft:oak_boat",
            position: [0.5, 64.0, 0.5],
            yaw: 0.0,
            steers,
            drive: None,
            velocity: [0.0; 3],
            motions: 0,
            on_ground: false,
            age: 0,
            no_gravity: false,
            vanishes: false,
            pitch: 0.0,
            head_yaw: 0.0,
            shown: None,
            pose: None,
            standing: false,
            places: 0,
            teleports: 0,
            seatings: 0,
            index: 0,
            count: 1,
            flight: None,
        }
    }

    #[test]
    fn a_second_passenger_rides_without_steering() {
        let (mut local, _) = joined();
        local.update_mount(Some(boat_mount(false)));
        assert!(local.is_riding());
        assert!(local.controlled_vehicle().is_none());
        let mut out = Vec::new();
        local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        assert!(
            out.iter()
                .all(|p| !matches!(p, Outgoing::SteerBoat(_) | Outgoing::MoveVehicle(_)))
        );
        local.update_mount(Some(boat_mount(true)));
        assert!(local.controlled_vehicle().is_some());
        local.update_mount(Some(boat_mount(false)));
        assert!(local.controlled_vehicle().is_none());
    }

    #[test]
    fn a_server_vehicle_move_is_echoed_when_it_changes_the_place() {
        let (mut local, _) = joined();
        local.update_mount(Some(boat_mount(true)));
        let mut out = Vec::new();
        let same = VehicleMove {
            position: [0.5, 64.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
        };
        local.vehicle_moved(&same, &mut out);
        assert_eq!(out.len(), 1);
        out.clear();
        let moved = VehicleMove {
            position: [3.5, 64.0, 0.5],
            ..same
        };
        local.vehicle_moved(&moved, &mut out);
        assert_eq!(out.len(), 1);
        assert!(matches!(
            &out[0],
            Outgoing::MoveVehicle(packet) if packet.position == [3.5, 64.0, 0.5]
        ));
    }

    fn horse_mount(steers: bool) -> Mount<'static> {
        let (up, forward) = MountKind::Horse.seat("minecraft:horse");
        Mount {
            id: 9,
            name: "minecraft:horse",
            position: [0.5, 64.0, 0.5],
            yaw: 0.0,
            steers,
            drive: Some(Drive {
                kind: MountKind::Horse,
                stats: MountStats {
                    speed: 0.225,
                    jump_strength: 0.7,
                    step_height: 1.0,
                },
                size: (1.3964844, 1.6),
                seat: (up, forward),
                velocity: [0.0; 3],
                on_ground: true,
                boost: None,
                cold: None,
                pose: None,
                standing: false,
            }),
            velocity: [0.0; 3],
            motions: 0,
            on_ground: false,
            age: 0,
            no_gravity: false,
            vanishes: false,
            pitch: 0.0,
            head_yaw: 0.0,
            shown: None,
            pose: None,
            standing: false,
            places: 0,
            teleports: 0,
            seatings: 0,
            index: 0,
            count: 1,
            flight: None,
        }
    }

    fn kinds(out: &[Outgoing]) -> Vec<&'static str> {
        out.iter()
            .map(|packet| match packet {
                Outgoing::PlayerCommand(_) => "command",
                Outgoing::Input(_) => "input",
                Outgoing::Move(MovePacket::Rot(_)) => "look",
                Outgoing::MoveVehicle(_) => "steer",
                Outgoing::TickEnd(_) => "end",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn a_saddled_horse_follows_the_keys_and_reports_its_place() {
        let (mut local, _) = joined();
        local.update_mount(Some(horse_mount(true)));
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        let mut out = Vec::new();
        local.advance(TICK_SECONDS, forward, &world(), &mut out);
        assert_eq!(kinds(&out), ["input", "look", "steer", "end"]);
        // The horse reads the keys of the tick before, so it starts one tick later.
        for _ in 0..10 {
            out.clear();
            local.advance(TICK_SECONDS, forward, &world(), &mut out);
        }
        let (id, horse, _) = local.controlled_vehicle().expect("steered horse");
        assert_eq!(id, 9);
        assert!(
            (horse[0] - 0.5).hypot(horse[2] - 0.5) > 0.5,
            "walked: {horse:?}"
        );
        // A server that sees the horse elsewhere puts it back and gets the place echoed.
        out.clear();
        local.vehicle_moved(
            &VehicleMove {
                position: [3.5, 64.0, 0.5],
                yaw: 0.0,
                pitch: 0.0,
            },
            &mut out,
        );
        assert_eq!(kinds(&out), ["steer"]);
        assert_eq!(local.controlled_vehicle().map(|v| v.1[0]), Some(3.5));
    }

    #[test]
    fn a_strider_mounted_while_cold_moves_at_cold_speed_from_its_first_tick() {
        let strider = |cold: bool| {
            let (up, forward) = MountKind::Strider.seat("minecraft:strider");
            Mount {
                id: 12,
                name: "minecraft:strider",
                position: [0.5, 64.0, 0.5],
                yaw: 0.0,
                steers: true,
                drive: Some(Drive {
                    kind: MountKind::Strider,
                    stats: MountStats {
                        speed: 0.175,
                        jump_strength: 0.0,
                        step_height: 1.0,
                    },
                    size: (0.9, 1.7),
                    seat: (up, forward),
                    velocity: [0.0; 3],
                    on_ground: true,
                    boost: Some(0),
                    cold: Some(cold),
                    pose: None,
                    standing: false,
                }),
                velocity: [0.0; 3],
                motions: 0,
                on_ground: false,
                age: 0,
                no_gravity: false,
                vanishes: false,
                pitch: 0.0,
                head_yaw: 0.0,
                shown: None,
                pose: None,
                standing: false,
                places: 0,
                teleports: 0,
                seatings: 0,
                index: 0,
                count: 1,
                flight: None,
            }
        };
        let (mut cold_local, _) = joined();
        let (mut warm_local, _) = joined();
        cold_local.update_mount(Some(strider(true)));
        warm_local.update_mount(Some(strider(false)));
        let moved = |local: &LocalPlayer| {
            let pos = local.controlled_vehicle().expect("strider").1;
            (pos[0] - 0.5).hypot(pos[2] - 0.5)
        };
        let mut prev_cold = moved(&cold_local);
        let mut last_cold_step = 0.0;
        let mut out = Vec::new();
        for _ in 0..10 {
            out.clear();
            cold_local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
            let now = moved(&cold_local);
            last_cold_step = now - prev_cold;
            prev_cold = now;
            out.clear();
            warm_local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        }
        let cold_dist = moved(&cold_local);
        let warm_dist = moved(&warm_local);
        assert!(cold_dist.is_finite() && warm_dist.is_finite());
        assert!(
            cold_dist > 0.0 && warm_dist > cold_dist,
            "cold={cold_dist} warm={warm_dist}"
        );
        // Once the server reports the strider is warm, following it switches off cold speed.
        cold_local.update_mount(Some(strider(false)));
        let RideKind::Mount(ride) = &cold_local.riding.as_ref().expect("riding").kind else {
            panic!("expected mount ride");
        };
        assert_eq!(ride.last_cold, Some(false));
        let before = moved(&cold_local);
        out.clear();
        cold_local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        let warm_step = moved(&cold_local) - before;
        assert!(
            warm_step.is_finite() && warm_step > last_cold_step,
            "cold_step={last_cold_step} warm_step={warm_step}"
        );
    }

    #[test]
    fn a_grounded_camels_dash_starts_the_fifty_four_tick_rest() {
        let (mut local, _) = joined();
        let mut camel = horse_mount(true);
        camel.name = "minecraft:camel";
        if let Some(drive) = &mut camel.drive {
            drive.kind = MountKind::Camel;
            drive.seat = MountKind::Camel.seat("minecraft:camel");
        }
        local.update_mount(Some(camel));
        let mut out = Vec::new();
        let held = Input {
            jump: true,
            ..Input::default()
        };
        for _ in 0..10 {
            local.advance(TICK_SECONDS, held, &world(), &mut out);
        }
        assert_eq!(local.jump_bar().map(|(_, rest)| rest), Some(false));
        // Let go: the charge goes out, the camel dashes on its next tick and rests.
        for _ in 0..3 {
            local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        }
        assert_eq!(local.jump_bar().map(|(_, rest)| rest), Some(true));
        for _ in 0..60 {
            local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        }
        assert_eq!(local.jump_bar().map(|(_, rest)| rest), Some(false));
    }

    #[test]
    fn letting_go_of_the_jump_key_sends_the_charge_before_the_keys() {
        let (mut local, _) = joined();
        local.update_mount(Some(horse_mount(true)));
        let mut out = Vec::new();
        let held = Input {
            jump: true,
            ..Input::default()
        };
        for _ in 0..3 {
            local.advance(TICK_SECONDS, held, &world(), &mut out);
        }
        assert!(local.jump_bar().is_some_and(|(bar, _)| bar > 0.0));
        out.clear();
        local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        let kinds = kinds(&out);
        assert_eq!(kinds[0], "command");
        assert!(matches!(
            &out[0],
            Outgoing::PlayerCommand(PlayerCommand {
                entity_id: 5,
                action: 3,
                jump_boost: 20,
            })
        ));
    }

    #[test]
    fn an_unsteered_or_unsaddled_horse_stays_with_the_server() {
        let (mut local, _) = joined();
        local.update_mount(Some(horse_mount(false)));
        assert!(local.controlled_vehicle().is_none());
        let mut unsaddled = horse_mount(true);
        unsaddled.drive = None;
        local.update_mount(Some(unsaddled));
        assert!(local.controlled_vehicle().is_none());
        assert!(local.jump_bar().is_none());
        local.update_mount(Some(horse_mount(true)));
        assert!(local.controlled_vehicle().is_some());
    }

    #[test]
    fn boarding_while_sprinting_sends_stop_after_the_vehicle_move() {
        let (mut local, _) = joined();
        local.sent_sprinting = true;
        local.update_mount(Some(boat_mount(true)));
        let mut out = Vec::new();
        local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        let steer = out
            .iter()
            .position(|p| matches!(p, Outgoing::MoveVehicle(_)))
            .expect("vehicle move");
        assert!(matches!(
            &out[steer + 1],
            Outgoing::PlayerCommand(PlayerCommand {
                action: COMMAND_STOP_SPRINTING,
                ..
            })
        ));
        assert!(!local.sent_sprinting);
    }

    #[test]
    fn boats_are_not_block_hits_for_digging() {
        let (mut local, _) = joined();
        local.player.pitch = 0.0;
        local.player.yaw = 0.0;
        local
            .vehicle_boxes
            .push(Aabb::new(0.0, 64.0, 2.0, 1.0, 67.0, 3.0));
        local.attack_held = true;
        let mut out = Vec::new();
        local.advance(
            TICK_SECONDS,
            Input::default(),
            &Flat {
                top: 60,
                loaded: true,
            },
            &mut out,
        );
        assert!(out.iter().all(|p| !matches!(p, Outgoing::Interact(_))));
        let boxed = WithEntityBoxes {
            world: &Flat {
                top: 60,
                loaded: true,
            },
            boxes: &local.vehicle_boxes,
        };
        assert!(local.crosshair_hit(&boxed).is_none());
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

    fn tick_ends(out: &[Outgoing]) -> usize {
        out.iter()
            .filter(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .count()
    }

    #[test]
    fn slow_frames_run_the_ticks_they_took() {
        for (dt, ticks) in [(0.2, 4), (0.5, 10), (3.0, 10)] {
            let (mut local, _) = joined();
            let mut out = Vec::new();
            local.advance(dt, Input::default(), &world(), &mut out);
            assert_eq!(tick_ends(&out), ticks, "{dt} s");
        }
    }

    #[test]
    fn the_fraction_of_a_tick_carries_over() {
        let mut clock = TickClock::default();
        assert_eq!(clock.advance(0.12), 2);
        assert!((clock.partial() - 0.4).abs() < 1.0e-4);
        assert_eq!(clock.advance(0.03), 1);
        assert_eq!(clock.advance(3.02), MAX_TICKS_PER_FRAME);
        assert!((clock.partial() - 0.4).abs() < 1.0e-4);
        assert_eq!(clock.advance(0.03), 1);
    }

    #[test]
    fn slow_frames_keep_real_time() {
        let mut clock = TickClock::default();
        let ticks: u32 = (0..100).map(|_| clock.advance(0.137)).sum();
        assert_eq!(ticks, 274);
    }

    #[test]
    fn a_caught_up_frame_sends_what_single_tick_frames_send() {
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        let (mut one, _) = joined();
        let mut together = Vec::new();
        one.advance(0.5, forward, &world(), &mut together);
        let (mut each, _) = joined();
        let mut apart = Vec::new();
        for _ in 0..10 {
            each.advance(TICK_SECONDS, forward, &world(), &mut apart);
        }
        assert_eq!(together, apart);
        let ticks: Vec<&[Outgoing]> = together
            .split_inclusive(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .collect();
        assert_eq!(ticks.len(), 10);
        for tick in ticks {
            assert!(matches!(tick.last(), Some(Outgoing::TickEnd(_))));
            let moves = tick
                .iter()
                .filter(|packet| matches!(packet, Outgoing::Move(_)))
                .count();
            assert_eq!(moves, 1);
        }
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
    fn a_missing_chunk_is_air_to_the_player() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let missing = Flat {
            top: -64,
            loaded: false,
        };
        let from = local.player().position[1];
        for _ in 0..3 {
            local.advance(0.05, Input::default(), &missing, &mut out);
        }
        assert_eq!(move_packets(&out), 3);
        assert!(local.player().position[1] < from);
    }

    #[test]
    fn velocity_packet_only_applies_to_the_local_entity() {
        let (mut local, _) = joined();
        local.apply_velocity(6, [1.0, 2.0, 3.0]);
        assert_eq!(local.player().velocity, [0.0; 3]);
        local.apply_velocity(5, [1.0, 2.0, 3.0]);
        assert_eq!(local.player().velocity, [1.0, 2.0, 3.0]);
    }

    /// `state_reconfigure` in `scenarios/1.21.11-network`: not even a Client Tick End goes out
    /// between the acknowledgement and the next Join Game.
    #[test]
    fn a_player_taken_out_of_the_world_is_silent_until_the_next_join() {
        let (mut local, mut out) = joined();
        let world = world();
        local.apply_experience(&SetExperience {
            progress: 0.5,
            level: 12,
            total: 200,
        });
        local.advance(0.05, Input::default(), &world, &mut out);
        out.clear();
        local.apply_event(&PlayEvent::StartConfiguration, &mut out);
        assert!(matches!(
            out.as_slice(),
            [Outgoing::AcknowledgeConfiguration]
        ));
        out.clear();
        for _ in 0..40 {
            local.advance(0.05, Input::default(), &world, &mut out);
        }
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(local.velocity(), [0.0; 3]);
        assert_eq!(local.xp_level(), 0);
        local.join(1, 0, false);
        local.apply_position(&sync([0.5, 64.0, 0.5]), &mut out);
        out.clear();
        local.advance(0.05, Input::default(), &world, &mut out);
        assert!(matches!(out.last(), Some(Outgoing::TickEnd(_))));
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
        // The real client flies without the permission (`speeds` in `1.21.11-network`).
        assert!(local.player().abilities.flying);
    }

    /// No packet, not even a Client Tick End, before the first Join Game or between two worlds.
    #[test]
    fn a_player_outside_of_any_world_does_nothing() {
        let (mut local, mut out) = joined();
        let world = world();
        local.advance(0.05, Input::default(), &world, &mut out);
        out.clear();
        local.leave_world();
        for _ in 0..40 {
            local.advance(0.05, Input::default(), &world, &mut out);
        }
        assert!(out.is_empty(), "{out:?}");
        assert!(!local.in_world());
        local.join(1, 0, false);
        local.advance(0.05, Input::default(), &world, &mut out);
        assert!(matches!(out.last(), Some(Outgoing::TickEnd(_))));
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

    #[test]
    fn the_field_of_view_follows_speed_bow_and_the_effects_option() {
        let settled = |movement: f64, walking: f32, effects: f32, flying: bool| {
            let (mut local, _) = joined();
            local.player.abilities.flying = flying;
            local.player.attributes.movement_speed = movement;
            local.player.abilities.walking_speed = walking;
            local.set_fov_effects(effects);
            for _ in 0..30 {
                local.tick_fov();
            }
            local.fov[1]
        };
        for (movement, walking, effects, flying, real) in [
            (0.14, 0.1, 1.0, false, 1.2),
            (0.04, 0.1, 1.0, false, 0.7),
            (0.2, 0.1, 1.0, false, 1.5),
            (1.0, 0.1, 1.0, false, 1.5),
            (0.0, 0.1, 1.0, false, 0.5),
            (0.1, 0.2, 1.0, false, 0.75),
            (0.1, 0.05, 1.0, false, 1.5),
            (0.1, 0.0, 1.0, false, 1.0),
            (0.14, 0.1, 0.5, false, 1.1),
            (0.14, 0.1, 0.0, false, 1.0),
            (0.1, 0.1, 1.0, true, 1.1),
            (0.14, 0.1, 1.0, true, 1.32),
        ] {
            let ours = settled(movement, walking, effects, flying);
            assert!(
                (ours - real).abs() < 1e-4,
                "{movement} {walking}: {ours} not {real}"
            );
        }
    }

    #[test]
    fn the_field_of_view_widens_tick_by_tick_like_the_real_client() {
        let (mut local, _) = joined();
        local.player.set_sprinting(true);
        for real in [1.075, 1.1125, 1.13125, 1.140625] {
            local.tick_fov();
            assert!((local.fov[1] - real).abs() < 1e-6, "{}", local.fov[1]);
        }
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
        local.press(Key::Attack);
        local.advance(0.05, Input::default(), &world(), &mut out);
        let packets = interactions(&out);
        assert_eq!(packets.len(), 2);
        let InteractionPacket::Action(start) = packets[0] else {
            panic!("expected a start action");
        };
        assert_eq!(start.status, 0);
        assert_eq!(start.location, BlockPos { x: 0, y: 63, z: 0 });
        assert_eq!(start.face, 1);
        assert!(matches!(packets[1], InteractionPacket::Swing(_)));
    }

    #[test]
    fn a_creative_click_that_breaks_does_not_continue_on_the_same_tick() {
        let mut local = looking_down();
        local.apply_abilities(ABILITY_INSTABUILD, 0.05, 0.1);
        let mut out = Vec::new();
        local.press(Key::Attack);
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert_eq!(
            interactions(&out).len(),
            2,
            "the broken block is not continued on the click tick"
        );
        assert_eq!(local.interactor.destroy_delay(), DESTROY_DELAY_TICKS);
    }

    #[test]
    fn survival_digs_while_held_and_cancels_on_release() {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press(Key::Attack);
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(matches!(
            interactions(&out)[..],
            [
                InteractionPacket::Action(_),
                InteractionPacket::Swing(_),
                InteractionPacket::Swing(_)
            ]
        ));
        out.clear();
        local.advance(0.05, Input::default(), &world(), &mut out);
        let packets = interactions(&out);
        assert!(matches!(packets[..], [InteractionPacket::Swing(_)]));
        out.clear();
        local.release_attack();
        local.advance(0.05, Input::default(), &world(), &mut out);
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
            local.tick(Input::default(), &world(), &world(), &mut Vec::new());
        }
        assert!(local.player().on_ground);
        local
    }

    /// `1.21.11-vibration/03_targets`, run 52142083810: a vibration to a sneaking player ends the
    /// packet's height over the feet.
    #[test]
    fn the_feet_of_a_sneaking_player_are_where_it_stands() {
        let mut local = LocalPlayer::new();
        local.player.position = [0.5, 4.0, 0.5];
        local.previous = local.player.position;
        local.player.pose = mako_physics_v774::pose::Pose::Crouching;
        let feet = local
            .feet_of(local.entity_id(), &Default::default())
            .unwrap();
        assert!((feet[1] - 4.0).abs() < 1e-6, "{feet:?}");
        assert_eq!(
            local.feet_of(local.entity_id() + 1, &Default::default()),
            None
        );
    }

    fn dig_until_stop(local: &mut LocalPlayer) -> u32 {
        let mut out = Vec::new();
        local.press(Key::Attack);
        for tick in 1..1000 {
            out.clear();
            local.tick(Input::default(), &world(), &world(), &mut out);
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
        local.press(Key::Attack);
        for _ in 0..10 {
            local.tick(Input::default(), &world(), &world(), &mut out);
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
        let mut attribute_names = vec!["minecraft:unused_attribute"; 26];
        attribute_names[0] = "minecraft:block_break_speed";
        attribute_names[1] = "minecraft:armor";
        attribute_names[2] = "minecraft:max_health";
        attribute_names[3] = "minecraft:movement_speed";
        attribute_names[4] = "minecraft:attack_speed";
        // The vanilla 1.21.11 network id measured in an Update Attributes body.
        attribute_names[25] = "minecraft:scale";
        let attributes = ReportNames::from_names(attribute_names);
        let effects = ReportNames::from_names([
            "minecraft:speed",
            "minecraft:haste",
            "minecraft:mining_fatigue",
            "minecraft:poison",
            "minecraft:wither",
            "minecraft:hunger",
            "minecraft:levitation",
            "minecraft:nausea",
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
    fn scale_attribute_network_id_is_resolved_with_the_report_names() {
        assert_eq!(dig_data().scale_attribute, Some(25));
    }

    /// `1.21.11-shots-blow/h_*`, oracle run 52324386624; with haste V the hand did not move at all.
    #[test]
    fn blows_take_as_long_as_recorded_under_haste_and_fatigue() {
        for (haste, conduit_power, mining_fatigue, ticks) in [
            (0, 0, 0, 6),
            (1, 0, 0, 5),
            (2, 0, 0, 4),
            (3, 0, 0, 3),
            (5, 0, 0, 1),
            (0, 0, 1, 8),
            (0, 0, 3, 12),
            (0, 1, 0, 5),
            (2, 0, 1, 4),
            (1, 3, 0, 3),
        ] {
            let effects = DigEffects {
                haste,
                conduit_power,
                mining_fatigue,
            };
            assert_eq!(effects.blow_ticks(), ticks, "{effects:?}");
        }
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

    /// Strength and turn of the view, fitted to real frames whose effect age and partial tick were
    /// recorded (oracle run 52139258582, `s05_nausea_full`, Distortion Effects at 100 %). Turns
    /// repeat every 180 degrees.
    #[test]
    fn nausea_grows_and_turns_like_the_real_client() {
        let mut local = hud_state();
        let mut out = Vec::new();
        let nausea = effect_packet(7, 20000, EFFECT_FLAG_BLEND);
        assert!(local.apply_event(&PlayEvent::MobEffect(nausea), &mut out));
        let mut age = 0;
        for (at, partial, strength, turn) in [
            (62, 0.08, 0.405, 67.5),
            (102, 0.16, 0.674, 168.1),
            (122, 0.22, 0.806, 128.7),
            (182, 0.26, 1.0, 8.8),
        ] {
            while age < at {
                local.tick(Input::default(), &world(), &world(), &mut out);
                age += 1;
            }
            let drawn = |[before, after]: [f32; 2]| before + (after - before) * partial;
            assert!((drawn(local.nausea) - strength).abs() < 0.004, "{at}");
            let off = (drawn(local.turn) - turn + 90.0).rem_euclid(180.0) - 90.0;
            assert!(off.abs() < 0.5, "{at}: {off}");
        }
    }

    /// The entries of Oracle run 52302009700 (`cs_portal_enter`): the fifth comes two ticks after
    /// 40 ticks inside and is silent.
    #[test]
    fn a_portal_is_heard_only_when_its_pull_begins_anew() {
        let mut strength = 0.0;
        let mut heard = Vec::new();
        for tick in 0..240 {
            let inside = [21..61, 91..96, 99..104, 131..171, 173..181]
                .iter()
                .any(|stay| stay.contains(&tick));
            let (next, begins) = portal_step(strength, inside);
            strength = next;
            heard.extend(begins.then_some(tick));
        }
        assert_eq!(heard, [21, 91, 99, 131]);
    }

    /// Oracle run 52315083880 (`cx_portal_again`): the ticks inside, the ticks outside after them,
    /// and whether the next entry was heard. 5 after 20 leaves the last bit of a float.
    #[test]
    fn a_portal_is_heard_again_once_its_pull_is_gone() {
        for (inside, outside, heard) in [
            (8, 10, true),
            (40, 5, false),
            (40, 8, false),
            (40, 9, false),
            (40, 10, true),
            (40, 11, true),
            (40, 13, true),
            (20, 3, false),
            (20, 4, false),
            (20, 5, false),
            (20, 6, true),
            (20, 8, true),
            (60, 12, false),
            (60, 14, false),
            (60, 15, true),
            (60, 16, true),
            (60, 18, true),
        ] {
            let stays = [(inside, true), (outside, false)];
            let left = stays.into_iter().fold(0.0, |strength, (ticks, inside)| {
                (0..ticks).fold(strength, |strength, _| portal_step(strength, inside).0)
            });
            assert_eq!(
                portal_step(left, true).1,
                heard,
                "{inside} in, {outside} out"
            );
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
    fn the_fire_overlay_follows_the_burning_flag_even_with_fire_resistance() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        let mut local = hud_state();
        let mut out = Vec::new();
        let flags = |bits: i8| SetEntityData {
            entity_id: 5,
            entries: vec![EntityDataEntry {
                index: METADATA_SHARED_FLAGS,
                value: EntityDataValue::Byte(bits),
            }],
        };
        assert!(!local.fire_overlay());
        local.apply_event(
            &PlayEvent::MobEffect(effect_packet(11, 600, 0x04)),
            &mut out,
        );
        local.apply_event(&PlayEvent::SetEntityData(flags(0x01)), &mut out);
        assert!(local.fire_overlay());
        local.apply_event(&PlayEvent::SetEntityData(flags(0x02)), &mut out);
        assert!(!local.fire_overlay());
        local.apply_event(&PlayEvent::SetEntityData(flags(0x01)), &mut out);
        local.game_mode = GAME_MODE_SPECTATOR;
        assert!(!local.fire_overlay());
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
        // Flag 2 is the swirl: only the first effect (flags 2) has it.
        assert!(effects[0].1.show_particles && !effects[1].1.show_particles);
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
    fn effects_count_down_and_stay_until_the_server_ends_them() {
        let mut local = hud_state();
        let mut out = Vec::new();
        local.apply_event(&PlayEvent::MobEffect(effect_packet(1, 3, 0x04)), &mut out);
        local.apply_event(&PlayEvent::MobEffect(effect_packet(4, -1, 0x04)), &mut out);
        for left in [2, 1, 0, 0, 0] {
            local.tick(Input::default(), &world(), &world(), &mut Vec::new());
            assert_eq!(local.status_effects().next().unwrap().1.duration, left);
        }
        assert_eq!(local.dig_effects.haste, 2);
        let remove = RemoveMobEffect {
            entity_id: 5,
            effect_id: 1,
        };
        local.apply_event(&PlayEvent::RemoveMobEffect(remove), &mut out);
        assert!(!local.has_effect("minecraft:haste"));
        assert_eq!(local.dig_effects.haste, 0);
        for _ in 0..100 {
            local.tick(Input::default(), &world(), &world(), &mut Vec::new());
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
        // Longest time left first, as the real client lists them.
        assert_eq!(icons, [(true, false, 300), (false, true, 90)]);
    }

    #[test]
    fn using_targets_the_block_under_the_crosshair() {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press(Key::Use);
        local.advance(0.05, Input::default(), &world(), &mut out);
        let packets = interactions(&out);
        // Oracle `empty_plain`: empty hands still try the block in both hands.
        let [
            InteractionPacket::UseItemOn(main),
            InteractionPacket::UseItemOn(offhand),
        ] = packets[..]
        else {
            panic!("expected main-hand and offhand use-on packets");
        };
        for (packet, hand, sequence) in [(&main, MAIN_HAND, 1), (&offhand, OFF_HAND, 2)] {
            assert_eq!(packet.hand, hand);
            assert_eq!(packet.location, BlockPos { x: 0, y: 63, z: 0 });
            assert_eq!(packet.direction, 1);
            assert_eq!(packet.cursor, [0.5, 1.0, 0.5]);
            assert_eq!(packet.sequence, sequence);
        }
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
        local.press(Key::Use);
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(interactions(&out).is_empty(), "empty hands send nothing");
        local.release_use();
        local.held = Slot {
            count: 1,
            item_id: 1,
            added: Vec::new(),
            removed: Vec::new(),
        };
        let mut out = Vec::new();
        local.press(Key::Use);
        local.advance(0.05, Input::default(), &world(), &mut out);
        let packets = interactions(&out);
        let [InteractionPacket::UseItem(use_item)] = packets[..] else {
            panic!("expected exactly one use-item packet");
        };
        assert_eq!(use_item.pitch, -90.0);
    }

    #[test]
    fn explosion_knockback_is_added_to_the_motion() {
        let (mut local, _) = joined();
        local.player.velocity = [0.1, -0.0784, 0.0];
        local.apply_explosion(None);
        assert_eq!(local.player.velocity, [0.1, -0.0784, 0.0]);
        local.apply_explosion(Some([0.25, 0.5, -0.5]));
        assert_eq!(local.player.velocity, [0.1 + 0.25, -0.0784 + 0.5, -0.5]);
    }

    #[test]
    fn hotbar_slots_are_selected_once_and_the_server_can_override() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.select_slot(3);
        local.select_slot(3);
        assert!(interactions(&out).is_empty());
        for _ in 0..3 {
            local.advance(0.05, Input::default(), &world(), &mut out);
        }
        let packets = interactions(&out);
        let [InteractionPacket::HeldSlot(held)] = packets[..] else {
            panic!("expected exactly one held-slot packet");
        };
        assert_eq!(held.slot, 3);
        assert_eq!(local.selected_slot(), 3);
        local.apply_held_slot(5);
        assert_eq!(local.selected_slot(), 5);
        local.select_slot(5);
        out.clear();
        for _ in 0..3 {
            local.advance(0.05, Input::default(), &world(), &mut out);
        }
        // The server's own change is answered with the same slot.
        assert_eq!(interactions(&out).len(), 1);
    }

    /// `1.21.11-held-slot`: the real client's held-slot packets while the server and the player
    /// change the slot in turn.
    #[test]
    fn held_slot_packets_match_the_real_client() {
        let scenario: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/scenarios/1.21.11-held-slot/01_server_slot.json"
        ))
        .unwrap();
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/traces/1.21.11-held-slot/server_slot.json"
        ))
        .unwrap();
        let ticks = trace
            .as_array()
            .or_else(|| trace["ticks"].as_array())
            .unwrap();
        let real: Vec<i64> = ticks
            .iter()
            .flat_map(|tick| tick["packets"].as_array().into_iter().flatten())
            .filter(|packet| packet["type"] == "held_item")
            .map(|packet| packet["slot"].as_i64().unwrap())
            .collect();

        let mut server = BTreeMap::new();
        for event in scenario["events"].as_array().unwrap() {
            server.insert(event["tick"].as_u64().unwrap(), event["held_slot"].clone());
        }
        let mut keys = BTreeMap::new();
        let mut start = 0;
        for step in scenario["steps"].as_array().unwrap() {
            if let Some(slot) = step["slot"].as_i64() {
                keys.insert(start, slot);
            }
            start += step["ticks"].as_u64().unwrap();
        }
        let (mut local, _) = joined();
        let flat = world();
        let mut out = Vec::new();
        for tick in 0..start {
            if let Some(slot) = server.get(&tick).and_then(serde_json::Value::as_i64) {
                local.apply_held_slot(slot as i32);
            }
            if let Some(&slot) = keys.get(&tick) {
                local.select_slot(slot as i16);
            }
            local.advance(0.05, Input::default(), &flat, &mut out);
        }
        let ours: Vec<i64> = interactions(&out)
            .into_iter()
            .filter_map(|packet| match packet {
                InteractionPacket::HeldSlot(held) => Some(i64::from(held.slot)),
                _ => None,
            })
            .collect();
        assert_eq!(ours, real);
        assert_eq!(ours, [5, 7, 2]);
    }

    /// `1.21.11-held-key`: the tick each held-slot packet of the real client goes out on, with
    /// the hotbar keys pressed the way the scenario pressed them.
    #[test]
    fn held_slot_keys_are_sent_on_the_real_clients_ticks() {
        let scenario: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/scenarios/1.21.11-held-key/01_key_slot.json"
        ))
        .unwrap();
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/traces/1.21.11-held-key/key_slot.json"
        ))
        .unwrap();
        let real: Vec<(i64, i64)> = trace["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|tick| {
                let at = tick["tick"].as_i64().unwrap();
                tick["packets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|packet| packet["type"] == "held_item")
                    .map(move |packet| (at, packet["slot"].as_i64().unwrap()))
            })
            .collect();

        let mut presses = BTreeMap::new();
        let mut start = 0;
        for step in scenario["steps"].as_array().unwrap() {
            let ticks = step["ticks"].as_u64().unwrap();
            presses.insert(start, step);
            start += ticks;
        }
        let (mut local, _) = joined();
        let flat = world();
        let (mut out, mut ours) = (Vec::new(), Vec::new());
        for tick in 0..start {
            if let Some(step) = presses.get(&tick) {
                for key in step["hotbar_keys"].as_array().into_iter().flatten() {
                    local.press(Key::Hotbar(key.as_i64().unwrap() as i16 - 1));
                }
                // The use key goes down on the same tick: it takes the new slot with it.
                if step["keys"] == "V" {
                    local.player.pitch = 90.0;
                    local.press(Key::Use);
                    local.release_use();
                }
            }
            local.advance(0.05, Input::default(), &flat, &mut out);
            for packet in interactions(&out) {
                if let InteractionPacket::HeldSlot(held) = packet {
                    ours.push((tick as i64, i64::from(held.slot)));
                }
            }
            out.clear();
        }
        assert_eq!(ours, real);
    }

    /// `1.21.11-shots-held-name` `03_key`: the name above the hotbar comes with the held-slot
    /// packet, one tick after the key, and the frames show it (glyph brightness over the floor)
    /// full up to tick 91, fading from 92 and gone on 100.
    #[test]
    fn the_held_name_shows_on_the_real_clients_ticks() {
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/traces/1.21.11-shots-held-name/03_key.json"
        ))
        .unwrap();
        let told = trace["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tick| {
                let mut packets = tick["packets"].as_array().into_iter().flatten();
                packets.any(|packet| packet["type"] == "held_item")
            })
            .and_then(|tick| tick["tick"].as_u64())
            .unwrap();
        let item = |item_id| Slot {
            count: 1,
            item_id,
            added: Vec::new(),
            removed: Vec::new(),
        };
        let hotbar = [item(1), item(2)];
        let name = || {
            vec![crate::v774_chat::FlatSpan {
                text: "Apple".to_string(),
                color: 0xffffff,
                bold: false,
                marks: 0,
                events: None,
                look: None,
            }]
        };
        let (mut local, _) = joined();
        let flat = world();
        let mut out = Vec::new();
        let mut held = crate::v774_held_name::HeldName::default();
        let mut shown = Vec::new();
        for tick in 0..=103 {
            if tick == 60 {
                local.press(Key::Hotbar(1));
            }
            local.advance(0.05, Input::default(), &flat, &mut out);
            let stack = &hotbar[local.named_slot() as usize];
            held.tick(local.take_hud_ticks(), stack, name);
            shown.push(held.alpha().map(|alpha| (alpha * 255.0).round() as i32));
        }
        assert_eq!(told, 61);
        assert_eq!(shown[60], None);
        assert!(shown[61..=91].iter().all(|alpha| *alpha == Some(255)));
        assert_eq!(
            shown[92..=100],
            [230, 204, 179, 153, 128, 102, 76, 51, 0].map(|alpha| (alpha > 0).then_some(alpha))
        );
    }

    /// Oracle run 52162028973 (`1.21.11-shots-held-name-click`): a click in the tick of the slot key
    /// tells the server the slot a tick sooner, but the name comes when it does without the click.
    #[test]
    fn a_click_does_not_bring_the_held_name_sooner() {
        for (key, click, told, named) in [
            (true, None, 1, 1),
            (true, Some(Key::Use), 0, 1),
            (false, None, 0, 0),
            (false, Some(Key::Use), 0, 0),
        ] {
            let (mut local, _) = joined();
            local.player.pitch = 90.0;
            let mut out = Vec::new();
            local.advance(0.05, Input::default(), &world(), &mut out);
            if key {
                local.press(Key::Hotbar(3));
            } else {
                local.select_slot(3);
            }
            let clicked = click.is_some();
            if let Some(click) = click {
                local.press(click);
            }
            let (mut told_at, mut named_at) = (None, None);
            for tick in 0..4 {
                out.clear();
                local.advance(0.05, Input::default(), &world(), &mut out);
                let tells = out.iter().any(|packet| {
                    matches!(packet, Outgoing::Interact(InteractionPacket::HeldSlot(_)))
                });
                told_at = told_at.or(tells.then_some(tick));
                named_at = named_at.or((local.named_slot() == 3).then_some(tick));
            }
            assert_eq!(
                (told_at, named_at),
                (Some(told), Some(named)),
                "{key} {clicked}"
            );
        }
    }

    /// `1.21.11-wheel`: a wheel turn is told at the start of the next tick, before what the tick
    /// does with it.
    #[test]
    fn a_wheel_change_is_told_on_the_next_tick() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.select_slot(2);
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(matches!(
            interactions(&out)[..],
            [InteractionPacket::HeldSlot(held)] if held.slot == 2
        ));
        out.clear();
        local.select_slot(4);
        local.press(Key::Drop { stack: false });
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(matches!(
            interactions(&out)[..],
            [InteractionPacket::HeldSlot(held), InteractionPacket::Action(_)] if held.slot == 4
        ));
    }

    #[test]
    fn an_attack_on_an_entity_tells_the_server_the_slot_first() {
        let (mut local, _) = joined();
        local.player.yaw = 0.0;
        local.player.pitch = 0.0;
        let [x, y, z] = local.player.position;
        let entity = EntityHit {
            id: 9,
            distance_sq: 4.0,
            bounds: Aabb::from_feet(x, y, z + 2.0, 0.6, 2.0),
        };
        let mut out = Vec::new();
        local.select_slot(4);
        let aim = Aim {
            entity: Some(entity),
            ..Aim::default()
        };
        local.attack(&world(), aim, &mut out);
        let packets = interactions(&out);
        assert!(
            matches!(packets[0], InteractionPacket::HeldSlot(held) if held.slot == 4),
            "{}",
            packets.len()
        );
        assert!(packets.len() > 1);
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

    /// A player with a speed attribute, armour, health, air and the gliding flag set.
    fn worn_player() -> LocalPlayer {
        use mako_protocol::v774::entities::clientbound::{AttributeModifier, EntityAttribute};
        let mut local = hud_state();
        local.join(5, 0, false);
        let mut out = Vec::new();
        local.apply_position(&sync([0.5, 64.0, 0.5]), &mut out);
        let packet = UpdateAttributes {
            entity_id: 5,
            attributes: vec![
                EntityAttribute {
                    id: 3,
                    base: 0.1,
                    modifiers: vec![AttributeModifier {
                        id: "test:speed".into(),
                        amount: 0.5,
                        operation: 1,
                    }],
                },
                EntityAttribute {
                    id: 1,
                    base: 8.0,
                    modifiers: Vec::new(),
                },
                EntityAttribute {
                    id: 2,
                    base: 30.0,
                    modifiers: Vec::new(),
                },
            ],
        };
        assert!(local.apply_event(&PlayEvent::Attributes(packet), &mut out));
        local.apply_health(&SetHealth {
            health: 7.5,
            food: 12,
            saturation: 1.0,
        });
        local.air = 100;
        local.player.ticks_frozen = 40;
        local.absorption = 4.0;
        local.on_fire = true;
        local.glowing = true;
        local.player.fall_flying = true;
        local
    }

    /// `1.21.11-own-worlds/respawn.json`: a new life starts on the first slot.
    #[test]
    fn a_respawn_goes_back_to_the_first_slot() {
        let mut local = worn_player();
        local.apply_held_slot(3);
        assert_eq!(local.selected_slot(), 3);
        local.respawn(5, 0, false, 0x00);
        assert_eq!(local.selected_slot(), 0);
    }

    /// `respawn_slot` of the own-world recordings: after a death on slot 3 the new player is on
    /// slot 0 and says so once.
    #[test]
    fn a_respawn_tells_the_server_about_the_first_slot() {
        let mut local = worn_player();
        local.settle_slot(3);
        local.respawn(5, 0, false, 0x00);
        assert_eq!(local.selected_slot(), 0);
        let told = |local: &mut LocalPlayer| {
            let mut out = Vec::new();
            local.send_selected_before(0, &mut out);
            out.iter()
                .filter(|packet| {
                    matches!(packet, Outgoing::Interact(InteractionPacket::HeldSlot(p)) if p.slot == 0)
                })
                .count()
        };
        assert_eq!(told(&mut local), 1);
        assert_eq!(told(&mut local), 0);
    }

    #[test]
    fn respawn_keeps_what_the_data_kept_mask_says_and_resets_the_rest() {
        let speed = worn_player().player.attributes.movement_speed;
        assert!((speed - 0.15).abs() < 1e-9, "{speed}");

        // 0x00 (a death): everything starts over, but the attributes keep their base values.
        let mut local = worn_player();
        local.respawn(5, 0, false, 0x00);
        // The server's base 0.1 is the double, not the physics default widened from a float.
        assert!((local.player.attributes.movement_speed - 0.1).abs() < 1e-8);
        assert_eq!((local.armor, local.max_health), (8.0, 30.0));
        assert_eq!(local.vitals(), VitalSigns::default());
        assert_eq!((local.air, local.player.ticks_frozen), (MAX_AIR_SUPPLY, 0));
        assert!(!local.on_fire && !local.player.fall_flying && local.absorption == 0.0);
        assert!(!local.is_glowing());
        assert!(!local.is_positioned());

        // 0x01: attributes only.
        let mut local = worn_player();
        local.respawn(5, 0, false, 0x01);
        assert!((local.player.attributes.movement_speed - speed).abs() < 1e-12);
        assert_eq!((local.armor, local.max_health), (8.0, 30.0));
        assert_eq!(local.vitals(), VitalSigns::default());
        assert_eq!((local.air, local.player.ticks_frozen), (MAX_AIR_SUPPLY, 0));
        assert!(!local.on_fire && !local.player.fall_flying);

        // 0x02: entity data only.
        let mut local = worn_player();
        local.respawn(5, 0, false, 0x02);
        // The server's base 0.1 is the double, not the physics default widened from a float.
        assert!((local.player.attributes.movement_speed - 0.1).abs() < 1e-8);
        assert_eq!((local.armor, local.max_health), (8.0, 30.0));
        assert_eq!(local.vitals().health, 7.5);
        assert_eq!(local.vitals().food, VitalSigns::default().food);
        assert_eq!(
            (local.air, local.player.ticks_frozen, local.absorption),
            (100, 40, 4.0)
        );
        assert!(local.on_fire && local.is_glowing() && local.player.fall_flying);

        // 0x03 (a dimension change) keeps both; the position is the server's to send again.
        let mut local = worn_player();
        local.respawn(9, 1, true, 0x03);
        assert!((local.player.attributes.movement_speed - speed).abs() < 1e-12);
        assert_eq!(local.vitals().health, 7.5);
        assert!(local.is_glowing());
        assert_eq!(
            (local.entity_id(), local.game_mode(), local.hardcore()),
            (9, 1, true)
        );
        assert!(!local.is_positioned());

        // Bits the protocol does not define change nothing.
        let mut local = worn_player();
        local.respawn(5, 0, false, 0xfc);
        assert!((local.player.attributes.movement_speed - 0.1).abs() < 1e-8);
        assert_eq!(local.vitals(), VitalSigns::default());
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

    fn suspended_dig() -> LocalPlayer {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press(Key::Attack);
        local.advance(0.05, Input::default(), &world(), &mut out);
        local.apply_rotation(&PlayerRotation {
            yaw: 0.0,
            relative_yaw: false,
            pitch: 0.0,
            relative_pitch: false,
        });
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(local.dig_progress().is_some());
        local
    }

    /// After a death the abilities come before the Respawn and not again, and a game mode event may
    /// come without them: the real client goes by the game mode then.
    #[test]
    fn the_game_mode_says_what_the_player_may_do() {
        use mako_protocol::v774::play::clientbound::{GameEvent, PlayerAbilities, Respawn};

        fn body<P: mako_protocol::Packet>(packet: &serde_json::Value) -> P {
            let wire = packet["wire"].as_str().unwrap();
            let bytes: Vec<u8> = (0..wire.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&wire[at..at + 2], 16).unwrap())
                .collect();
            P::decode_body(&mut bytes.as_slice()).unwrap()
        }

        for (name, mode, until) in [
            ("50_respawn_creative", 1, 44),
            ("51_respawn_spectator", 3, 70),
            ("52_respawn_survival", 0, 70),
            ("53_respawn_immediate_creative", 1, 44),
            ("54_mode_event_alone", 0, 80),
        ] {
            let folder = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../mako-difftest/traces/1.21.11-screens-closed"
            );
            let trace = std::fs::read(format!("{folder}/{name}.json")).unwrap();
            let trace: serde_json::Value = serde_json::from_slice(&trace).unwrap();
            let mut local = LocalPlayer::new();
            local.join(1, mode, false);
            for tick in &trace["ticks"].as_array().unwrap()[1..until] {
                for packet in tick["packets"].as_array().unwrap() {
                    let event = match packet["type"].as_str().unwrap() {
                        "recv_player_abilities" => {
                            PlayEvent::Abilities(body::<PlayerAbilities>(packet))
                        }
                        "recv_game_event" => PlayEvent::GameEvent(body::<GameEvent>(packet)),
                        "recv_respawn" => {
                            let respawn: Respawn = body(packet);
                            local.respawn(1, respawn.spawn.game_mode, false, respawn.copy_metadata);
                            continue;
                        }
                        _ => continue,
                    };
                    local.apply_event(&event, &mut Vec::new());
                }
                let ours = local.player().abilities;
                let real = &tick["spectator"];
                assert_eq!(
                    (Some(ours.flying), Some(ours.may_fly), Some(ours.instabuild)),
                    (
                        real["flying"].as_bool(),
                        real["may_fly"].as_bool(),
                        tick["creative_mode"].as_bool()
                    ),
                    "{name} tick {}",
                    tick["tick"]
                );
            }
        }
    }

    #[test]
    fn a_game_mode_change_keeps_a_suspended_dig() {
        let mut local = suspended_dig();
        let mut out = Vec::new();
        let event = mako_protocol::v774::play::clientbound::GameEvent {
            reason: GAME_EVENT_CHANGE_GAME_MODE,
            value: 1.0,
        };
        assert!(local.apply_event(&PlayEvent::GameEvent(event), &mut out));
        assert!(
            local.dig_progress().is_some(),
            "the 1.21.11 oracle keeps the dig across a game-mode change"
        );
        local.release_attack();
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(
            interactions(&out)
                .iter()
                .any(|packet| matches!(packet, InteractionPacket::Action(_))),
            "releasing still aborts the preserved dig"
        );
    }

    #[test]
    fn a_server_side_block_update_keeps_a_suspended_dig() {
        let mut local = suspended_dig();
        let mut out = Vec::new();
        for state in [0, 1] {
            let update = mako_protocol::v774::play::clientbound::BlockUpdate {
                location: BlockPos { x: 0, y: 63, z: 0 },
                block_state: state,
            };
            assert!(!local.apply_event(&PlayEvent::BlockUpdate(update), &mut out));
            assert!(
                local.dig_progress().is_some(),
                "server air and replacement updates do not clear the dig"
            );
        }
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

    /// `110_attack_key_released_on_death_screen`, `112_attack_key_immediate_respawn`.
    #[test]
    fn a_dig_waits_behind_the_death_screen_and_ends_at_once_without_one() {
        let tick = |local: &mut LocalPlayer| {
            let mut out = Vec::new();
            local.advance(0.05, Input::default(), &world(), &mut out);
            interactions(&out).len()
        };
        for screen in [true, false] {
            let mut local = looking_down();
            local.press(Key::Attack);
            assert_eq!(tick(&mut local), 3);
            dead(&mut local);
            assert!(local.is_dead());
            if screen {
                local.set_screen(true, false);
                assert_eq!(tick(&mut local), 0);
                local.respawn(1, 0, false, 0);
                local.set_screen(false, false);
                local.hold_again(true, false);
                assert_eq!(tick(&mut local), 0, "the key is still down");
                local.release_attack();
            }
            assert!(local.is_destroying());
            assert_eq!(tick(&mut local), 1);
            assert!(!local.is_destroying());
        }
    }

    #[test]
    fn death_freezes_interaction_and_movement() {
        let mut local = looking_down();
        dead(&mut local);
        let mut out = Vec::new();
        local.press(Key::Attack);
        local.press(Key::Use);
        local.press(Key::Hotbar(3));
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
            assert!(
                !matches!(packet, Outgoing::Interact(_)),
                "no interaction packets while dead"
            );
        }
        assert_eq!(local.player().position[0], start[0]);
        assert_eq!(local.player().position[2], start[2]);
    }

    /// The movement packets of the recorded death (`1.21.11-death-screen`, `death_short`), as
    /// ticks after the death reached the client: the reminder of a standing player keeps coming
    /// while the body is there and no longer once it is gone, until the respawn.
    #[test]
    fn a_dead_player_sends_the_recorded_movement_packets() {
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/traces/1.21.11-death-screen/death_short.json"
        ))
        .unwrap();
        let ticks = trace["ticks"].as_array().unwrap();
        let sent = |tick: &serde_json::Value, name: &str| {
            let packets = tick["packets"].as_array();
            packets.is_some_and(|all| all.iter().any(|packet| packet["type"] == name))
        };
        let at = |name: &str| {
            let tick = ticks.iter().find(|tick| sent(tick, name)).unwrap();
            tick["tick"].as_i64().unwrap()
        };
        let death = at("recv_damage_event");
        let respawn = at("client_status");
        let recorded: Vec<i64> = ticks
            .iter()
            .filter(|tick| sent(tick, "position"))
            .map(|tick| tick["tick"].as_i64().unwrap())
            .filter(|tick| (death..respawn).contains(tick))
            .map(|tick| tick - death)
            .collect();
        assert_eq!(recorded, [8]);

        let (mut local, mut out) = joined();
        let flat = world();
        let mut tick = |local: &mut LocalPlayer| {
            out.clear();
            local.advance(0.05, Input::default(), &flat, &mut out);
            out.iter()
                .filter(|packet| matches!(packet, Outgoing::Move(_)))
                .count()
        };
        for _ in 0..40 {
            tick(&mut local);
        }
        // Standing still, one reminder every 20 ticks; die 8 ticks before one is due.
        while tick(&mut local) == 0 {}
        // The tick the damage arrives on is already a dead one.
        for _ in 0..20 - 8 - 1 {
            assert_eq!(tick(&mut local), 0);
        }
        dead(&mut local);
        let ours: Vec<i64> = (0..respawn - death)
            .filter(|_| tick(&mut local) > 0)
            .collect();
        assert_eq!(ours, recorded);

        local.apply_health(&SetHealth {
            health: 20.0,
            food: 20,
            saturation: 5.0,
        });
        let after: usize = (0..20).map(|_| tick(&mut local)).sum();
        assert_eq!(after, 1, "the reminders are back after the respawn");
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
        local.press(Key::Attack);
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert_eq!(interactions(&out).len(), 3);
    }

    fn empty_world() -> World {
        let dimension = mako_world_v774::Dimension::OVERWORLD;
        let mut world = World::new(dimension);
        world.insert_column(
            0,
            0,
            mako_world_v774::Column {
                sections: vec![mako_world_v774::Section::Uniform(0); dimension.sections()],
                biomes: Vec::new(),
                sky_light: Vec::new(),
                block_light: Vec::new(),
                block_entities: Default::default(),
            },
        );
        world
    }

    const STONE: mako_world_v774::BlockState = 1;
    const AT: [i32; 3] = [3, 64, 3];

    fn state_at(world: &World) -> Option<mako_world_v774::BlockState> {
        world.block(AT[0], AT[1], AT[2])
    }

    #[test]
    fn a_predicted_block_is_there_until_the_server_answers() {
        let mut world = empty_world();
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 4);
        assert_eq!(state_at(&world), Some(STONE));
        // An acknowledgement of an earlier sequence changes nothing.
        assert!(predictions.acknowledge(&mut world, 3).is_empty());
        assert_eq!(state_at(&world), Some(STONE));
    }

    #[test]
    fn a_rejection_with_a_block_update_to_air_removes_the_block_at_the_ack() {
        let mut world = empty_world();
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 4);
        // The update is held, so the block stays until the acknowledgement.
        assert!(predictions.hold(AT, 0));
        assert_eq!(state_at(&world), Some(STONE));
        assert_eq!(predictions.acknowledge(&mut world, 4), vec![AT]);
        assert_eq!(state_at(&world), Some(0));
        assert!(predictions.pending.is_empty());
    }

    #[test]
    fn a_rejection_without_a_block_update_restores_the_old_state_at_the_ack() {
        let mut world = empty_world();
        world.set_block(AT[0], AT[1], AT[2], 7);
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 9);
        assert_eq!(state_at(&world), Some(STONE));
        predictions.acknowledge(&mut world, 9);
        assert_eq!(state_at(&world), Some(7));
    }

    #[test]
    fn an_accepted_placement_keeps_the_servers_state() {
        let mut world = empty_world();
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 2);
        assert!(predictions.hold(AT, STONE));
        predictions.acknowledge(&mut world, 2);
        assert_eq!(state_at(&world), Some(STONE));
    }

    #[test]
    fn updates_for_other_cells_are_not_held() {
        let mut predictions = BlockPredictions::default();
        let mut world = empty_world();
        predictions.predict(&mut world, AT, STONE, 1);
        assert!(!predictions.hold([4, 64, 3], 5));
        assert!(!BlockPredictions::default().hold(AT, 5));
    }

    #[test]
    fn a_later_prediction_for_the_cell_survives_an_earlier_ack() {
        let mut world = empty_world();
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 1);
        predictions.predict(&mut world, AT, STONE, 2);
        predictions.hold(AT, 0);
        assert!(predictions.acknowledge(&mut world, 1).is_empty());
        assert_eq!(state_at(&world), Some(STONE));
        predictions.acknowledge(&mut world, 2);
        assert_eq!(state_at(&world), Some(0));
    }

    fn world_with(kind: &str, position: [f64; 3], data: i32) -> World {
        let mut world = empty_world();
        let kinds = [mako_protocol::v774::configuration::Registry {
            id: "minecraft:entity_type".into(),
            entries: vec![mako_protocol::v774::configuration::RegistryEntry {
                id: kind.into(),
                data: None,
            }],
        }];
        world.registries = RegistryLookups::from_registries(&kinds, &[]).unwrap();
        world
            .entities
            .spawn(&mako_protocol::v774::entities::clientbound::SpawnEntity {
                entity_id: 10,
                uuid: 10,
                kind: 0,
                position,
                velocity: Default::default(),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data,
            });
        world
    }

    /// The spectator's camera (Minecraft Wiki, page "Attribute"); the mounts are in `camera_1211`.
    #[test]
    fn a_watched_mob_is_seen_from_its_own_camera_distance() {
        let mut world = world_with("minecraft:ghast", [0.0, 64.0, 0.0], 0);
        let mut local = LocalPlayer::new();
        local.dig_data = dig_data();
        local.join(1, 0, false);
        assert_eq!(local.camera_distance(&world, None), 4.0);
        assert_eq!(local.camera_distance(&world, Some(10)), 8.0);
        world.entities.update_attributes(&UpdateAttributes {
            entity_id: 10,
            attributes: vec![EntityAttribute {
                id: 25,
                base: 0.5,
                modifiers: Vec::new(),
            }],
        });
        assert_eq!(local.camera_distance(&world, Some(10)), 4.0);
        // Nothing is there.
        assert_eq!(local.camera_distance(&world, Some(11)), 4.0);
    }

    /// A Respawn into the same world keeps its entities (`respawn_same_keeps_entities` in
    /// `1.21.11-network/limbo-again`): one that has walked is where it walked to, not where it once
    /// came into view.
    #[test]
    fn a_respawn_into_the_same_world_moves_none_of_its_entities() {
        let mut world = world_with("minecraft:zombie", [0.0, 64.0, 0.0], 0);
        world.entities.place(10, [20.0, 64.0, 0.0], 0.0);
        let registry = BlockRegistry::empty();
        let mut local = LocalPlayer::new();
        local.join(1, 0, false);
        let place = |local: &mut LocalPlayer, ticks: u32| {
            for _ in 0..ticks {
                local.follow_others(&WorldCollider::new(&world, &registry));
            }
            local.place_of(world.entities.get(10).unwrap())
        };
        assert_eq!(place(&mut local, 5), [20.0, 64.0, 0.0]);
        local.respawn(1, 0, false, 0);
        assert_eq!(place(&mut local, 1), [20.0, 64.0, 0.0]);
        // In a new world everything has just come.
        local.world_emptied();
        assert!(place(&mut local, 1)[0] < 20.0);
    }

    #[test]
    fn a_long_weapon_still_finds_targets_past_the_reach_of_the_hand() {
        let world = world_with("minecraft:zombie", [0.0, 0.0, 20.0], 0);
        let mut local = LocalPlayer::new();
        assert_eq!(local.targets_in_reach(&world).count(), 0);
        local.held_attack.range = Some(v774_item_attack::AttackRange {
            survival: [0.0, 24.0],
            creative: [0.0, 24.0],
            margin: 0.0,
        });
        assert_eq!(local.targets_in_reach(&world).count(), 1);
    }

    /// Whoever sits on the player is left out of what is in its way, until it gets off or is gone.
    #[test]
    fn riders_of_the_player_are_no_obstacle() {
        let mut world = world_with("minecraft:shulker", [0.0, 64.0, 0.0], 0);
        world
            .entities
            .spawn(&mako_protocol::v774::entities::clientbound::SpawnEntity {
                entity_id: 11,
                uuid: 11,
                kind: 0,
                position: [0.0, 64.0, 0.0],
                velocity: Default::default(),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
        let registry = BlockRegistry::empty();
        let mut local = LocalPlayer::new();
        local.join(1, 0, false);
        local.player.position = [20.0, 64.0, 0.0];
        let boxes = |local: &mut LocalPlayer, world: &World| {
            local.follow_others(&WorldCollider::new(world, &registry));
            local.gather_pushers(world, "");
            (
                local.vehicle_boxes.len(),
                local.targets_in_reach(world).count(),
            )
        };
        assert_eq!(boxes(&mut local, &world), (0, 0));
        // One on the player's head and the other on that one's.
        local.passengers_changed(1, &[10]);
        world.entities.get_mut(10).unwrap().passengers = vec![11];
        assert_eq!(boxes(&mut local, &world), (0, 0));
        let above = local.place_of(world.entities.get(11).unwrap());
        assert!((above[1] - 66.8).abs() < 0.1, "{above:?}");
        // Off, they stay where they were.
        local.passengers_changed(1, &[]);
        assert_eq!(boxes(&mut local, &world), (2, 2));
        local.passengers_changed(1, &[10]);
        local.entities_removed(&[10]);
        assert!(local.riders().is_empty());
        local.passengers_changed(1, &[11]);
        local.world_emptied();
        assert!(local.riders().is_empty());
    }

    /// Their box is up to a block away from the block the server sends.
    #[test]
    fn what_hangs_is_found_up_to_the_full_reach() {
        for (kind, facing, far_side) in [
            ("minecraft:leash_knot", 0, 0.6875),
            ("minecraft:item_frame", 1, 0.875),
            ("minecraft:glow_item_frame", 0, 0.875),
            ("minecraft:painting", 4, 1.0),
        ] {
            let world = world_with(kind, [0.0, 64.0, 0.0], facing);
            let mut local = LocalPlayer::new();
            local.player.attributes.entity_interaction_range = 5.0;
            for axis in [0, 2] {
                local.player.position = [0.5, 64.0, 0.5];
                local.player.position[axis] = far_side + 4.9;
                assert_eq!(local.targets_in_reach(&world).count(), 1, "{kind} {axis}");
            }
        }
    }

    /// A painting of four blocks can be hit at its edge, as far from the block it hangs in as F3+B
    /// shows it.
    #[test]
    fn a_large_painting_is_a_target_all_over() {
        use mako_protocol::v774::slot::{PaintingVariantData, RegistryHolder};
        let mut world = world_with("minecraft:painting", [0.0, 64.0, 0.0], 3);
        let mut local = LocalPlayer::new();
        local.player.attributes.entity_interaction_range = 5.0;
        local.player.position = [2.25, 64.0, 2.0];
        local.player.yaw = 180.0;
        let width = |world: &World, local: &LocalPlayer| {
            let targets: Vec<_> = local.targets_in_reach(world).collect();
            assert_eq!(targets.len(), 1);
            targets[0].bounds.max_x - targets[0].bounds.min_x
        };
        assert_eq!(width(&world, &local), 1.0);
        let picture = PaintingVariantData {
            width: 4,
            height: 4,
            asset_id: "minecraft:pointer".into(),
            title: None,
            author: None,
        };
        let variant = RegistryHolder::Direct(Box::new(picture));
        let painting = world.entities.get_mut(10).unwrap();
        painting
            .metadata
            .insert(9, EntityDataValue::PaintingVariant(Box::new(variant)));
        assert_eq!(width(&world, &local), 4.0);
    }

    /// Wherever the server puts a dragon, a click far from it finds none of its parts.
    #[test]
    fn a_dragon_at_places_that_are_no_numbers_catches_no_click() {
        let home = [0.0, 100.0, 0.0];
        let far = [300.0, 100.0, 300.0];
        let looks = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.6, 0.0, -0.8]];
        let heights = [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            1.0e300,
            -1.0e300,
        ];
        let yaws = [f32::INFINITY, f32::NAN, 1.0e30, 45.0];
        for (height, yaw) in heights.into_iter().flat_map(|h| yaws.map(|yaw| (h, yaw))) {
            let mut world = world_with("minecraft:ender_dragon", home, 0);
            let mut local = LocalPlayer::new();
            let mut tick = |world: &World| {
                let name = |kind| world.registries.entity_type_name(kind).unwrap_or("");
                local.others.track_rules(&world.entities, |entity| {
                    motion_rules_for(name(entity.kind), entity)
                });
                local.others.advance(TICK_SECONDS, &world.entities);
                let dragon = world.entities.get(10).unwrap();
                let parts = local.dragon_targets(dragon);
                for look in looks {
                    let targets = parts.into_iter().flatten();
                    let hit = pick_entity(far, look, 5.0, None, targets);
                    assert_eq!(hit, None, "{height} {yaw}");
                }
                parts.into_iter().flatten().count()
            };
            assert_eq!(tick(&world), DRAGON_PARTS);
            for step in 0..60 {
                let (place, turn) = match step % 3 {
                    0 => ([0.0, height, 0.0], 0.0),
                    1 => (home, yaw),
                    _ => (home, 0.0),
                };
                if step < 30 {
                    world.entities.place(10, place, turn);
                } else {
                    world.entities.place(10, home, 0.0);
                }
                tick(&world);
            }
        }
    }

    #[test]
    fn sizes_that_are_no_numbers_do_not_catch_every_click() {
        let place = [0.0, 0.0, 3.0];
        let mut world = world_with("minecraft:zombie", place, 0);
        let zombie = world.entities.get_mut(10).unwrap();
        let bounds = |entity: &mako_world_v774::Entity| {
            PickTarget::from_entity("minecraft:zombie", entity, place, Some(5)).map(|t| t.bounds)
        };
        let mut smallest = zombie.clone();
        let scale = AttributeInstance {
            base: 0.0625,
            modifiers: Default::default(),
        };
        smallest.attributes.insert(5, scale);
        let broken = AttributeInstance {
            base: f64::NAN,
            modifiers: Default::default(),
        };
        zombie.attributes.insert(5, broken);
        assert_eq!(bounds(zombie), bounds(&smallest));

        zombie.metadata.insert(8, EntityDataValue::Float(f32::NAN));
        let target = PickTarget::from_entity("minecraft:interaction", zombie, place, None);
        assert_eq!(target, None);
    }

    #[test]
    fn a_spectator_has_no_hand() {
        let mut local = LocalPlayer::new();
        assert!(local.has_hand());
        local.game_mode = GAME_MODE_SPECTATOR;
        assert!(!local.has_hand());
    }

    #[test]
    fn a_spectator_keeps_its_hotbar_slot() {
        let mut local = LocalPlayer::new();
        local.game_mode = GAME_MODE_SPECTATOR;
        local.select_slot(3);
        assert_eq!(local.selected_slot(), 0);
    }

    #[test]
    fn a_ping_carries_the_time_since_the_program_started() {
        let before = i64::try_from(mako_client_base::startup::elapsed().as_millis()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(clock_millis() >= before + 30);
    }

    /// Seen in oracle runs 52142511949 and 52145570307; the ping goes out before the
    /// movement, and before the end of the tick times when both change.
    #[test]
    fn the_charts_send_what_the_real_client_sends() {
        let mut local = settled();
        let mut tick = |tick_times, ping| {
            let mut out = Vec::new();
            local.set_charts(tick_times, ping);
            local.tick(Input::default(), &world(), &world(), &mut out);
            out.iter()
                .filter_map(|packet| match packet {
                    Outgoing::TickTimes(on) => Some(if *on { "ask" } else { "end" }),
                    Outgoing::PingRequest(_) => Some("ping"),
                    Outgoing::Move(_) => Some("move"),
                    Outgoing::TickEnd(_) => Some("tick"),
                    _ => None,
                })
                .filter(|kind| *kind != "move")
                .collect::<Vec<_>>()
        };
        assert_eq!(tick(false, false), ["tick"]);
        assert_eq!(tick(true, false), ["ask", "tick"]);
        assert_eq!(tick(true, false), ["tick"]);
        assert_eq!(tick(false, true), ["ping", "end", "tick"]);
        assert_eq!(tick(false, true), ["ping", "tick"]);
        assert_eq!(tick(false, false), ["tick"]);
        assert_eq!(tick(true, false), ["ask", "tick"]);
        // 75 seconds with the chart in oracle run 52172422578, `minute`.
        for _ in 0..1500 {
            assert_eq!(tick(true, false), ["tick"]);
        }
        assert_eq!(tick(false, false), ["end", "tick"]);
    }
}
