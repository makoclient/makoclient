//! The first-person hand of the 1.21.11 client: the right arm of the player
//! skin, or the held item, at the vanilla hand position with the six-tick
//! swing.

use std::collections::HashMap;

use glam::{Mat3, Mat4};
use mako_assets::{Displays, HELD_ATLAS, HeldSprite, ItemDisplay};
use mako_protocol::v774::slot::{DataComponent, RegistryHolder, Slot};
use mako_render::first_person::{
    BRUSH_STROKE_TICKS, Bobbing, FLIGHT_TICKS, HandPose, HandUse, flying_item,
};
use mako_render::player_model::{ArmPose, PartKind};
use mako_render::v774::hand::{COLOURED_PART, arm_part_quads, display_matrix, held_quads};
use mako_render::v774::held_trident_quads;
use mako_render::v774::{EntityMeshV774, MobQuad};
use mako_world::SkinModel;

use crate::v774_game::entities::item_cells::Item;
use crate::v774_game::entities::worn_head::{HeadKind, WornHeads};
use crate::v774_game::sheet_pool::{SheetPool, Upload};
use crate::v774_item_use::{loaded_crossbow_model, on_last_point};
use crate::visual::HandShift;

/// How long a blow takes, in ticks, unless the item says another time.
pub const SWING_TICKS: i32 = 6;

/// What the hand that swings holds: how long its blow takes, in ticks, and whether it is a stab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blow {
    pub ticks: i32,
    pub stabs: bool,
}

/// The blow of either hand, counted in ticks (`1.21.11-shots-blow`, oracle run 52319286457): the hand
/// is still until the tick after the click, and a blow that the next one cuts short runs to its end
/// within the tick of that click.
#[derive(Debug, Default)]
pub struct Swing {
    /// Ticks since that of the click, -1 until it is over; `None` when no blow runs.
    ticks: Option<i32>,
    off_hand: bool,
    stabs: bool,
    /// How far the blow was before the last tick and after it.
    progress: [f32; 2],
}

impl Swing {
    /// Another blow only starts once the running one is half over.
    pub fn trigger(&mut self, off_hand: bool, blow: Blow) {
        if self
            .ticks
            .is_none_or(|ticks| ticks < 0 || ticks >= blow.ticks / 2)
        {
            self.ticks = Some(-1);
            self.off_hand = off_hand;
        }
    }

    /// Ends a tick; `held` tells what the main hand or the off hand (`true`) holds by now.
    pub fn tick(&mut self, held: impl FnOnce(bool) -> Blow) {
        let mut after = 0.0;
        if let Some(ticks) = &mut self.ticks {
            let blow = held(self.off_hand);
            self.stabs = blow.stabs;
            *ticks += 1;
            if *ticks < blow.ticks {
                after = *ticks as f32 / blow.ticks as f32;
            } else {
                self.ticks = None;
            }
        }
        self.progress = [self.progress[1], after];
    }

    /// How far the blow is, 0 to 1, `partial` of a tick after the last one.
    pub fn progress(&self, off_hand: bool, partial: f32) -> f32 {
        if off_hand != self.off_hand {
            return 0.0;
        }
        let [before, after] = self.progress;
        let end = if after < before { 1.0 } else { after };
        before + (end - before) * partial
    }

    fn stab(&self, off_hand: bool, partial: f32) -> Option<HandUse> {
        let progress = self.progress(off_hand, partial);
        (self.stabs && progress > 0.0).then_some(HandUse::Stab { progress })
    }
}

/// The shield as a raised one is another model.
const BOW: &str = "minecraft:bow";
const TRIDENT: &str = "minecraft:trident";
const SHIELD: &str = "minecraft:shield";
const SHIELD_RAISED: &str = "minecraft:shield_blocking";
/// How far the item that saved the player flies next to the middle, in blocks: up and down, and to
/// the sides times the shape of the window. 308 flights in three windows stay within it, the widest
/// one at 0.2995 (`1.21.11-totem-pop/pops_many`, run 53224869754).
const DRIFT: f32 = 0.3;
/// How many baked items the hands keep.
const MAX_BAKED: usize = 128;
/// The longest side a texture keeps in the first person; a finer one is drawn at a half, a third
/// and so on of its size.
pub const HAND_FINEST: u32 = 256;
/// The models of a loaded crossbow, which the client names instead of the item.
const LOADED: [&str; 2] = ["minecraft:crossbow_arrow", "minecraft:crossbow_firework"];

/// The stage models of a drawn bow: the item definition switches at 0.65 and 0.9 of a second of
/// use (13 and 18 ticks).
fn bow_stage(drawn: f32) -> &'static str {
    if drawn >= 18.0 {
        "minecraft:bow_pulling_2"
    } else if drawn >= 13.0 {
        "minecraft:bow_pulling_1"
    } else {
        "minecraft:bow_pulling_0"
    }
}

/// The model an item in use is drawn with when its item definition picks another one, in the
/// hand and in the slot alike; `None` keeps the item's own. The thresholds are the definitions'
/// own (`items/crossbow.json`, `items/brush.json`).
pub fn use_model(item: &str, using: HandUse) -> Option<&'static str> {
    Some(match (item, using) {
        (BOW, HandUse::Bow { drawn }) => bow_stage(drawn),
        ("minecraft:crossbow", HandUse::Crossbow { drawn, charge }) => {
            let pull = drawn / charge.max(1.0);
            if pull >= 1.0 {
                "minecraft:crossbow_pulling_2"
            } else if pull >= 0.58 {
                "minecraft:crossbow_pulling_1"
            } else {
                "minecraft:crossbow_pulling_0"
            }
        }
        ("minecraft:brush", HandUse::Brush { remaining }) => {
            let stroke = remaining.rem_euclid(BRUSH_STROKE_TICKS) / BRUSH_STROKE_TICKS;
            if stroke >= 0.75 {
                "minecraft:brush_brushing_2"
            } else if stroke >= 0.5 {
                "minecraft:brush_brushing_1"
            } else if stroke >= 0.25 {
                "minecraft:brush_brushing_0"
            } else {
                return None;
            }
        }
        ("minecraft:goat_horn", HandUse::Horn) => "minecraft:tooting_goat_horn",
        (TRIDENT, HandUse::Trident { .. }) => "minecraft:trident_throwing",
        (SHIELD, HandUse::Block) => SHIELD_RAISED,
        _ => return None,
    })
}

/// The icon the slot of an item in use shows instead of the item's own. A raised trident keeps its
/// flat one, and both shield models lie in the slot in the same way.
pub fn use_icon(item: &str, using: HandUse) -> Option<&'static str> {
    use_model(item, using)
        .filter(|model| *model != SHIELD_RAISED && *model != "minecraft:trident_throwing")
}

/// The model an item shows in a hand, where that is another than its flat one.
pub fn hand_model(item: &str) -> &str {
    match item {
        TRIDENT => "minecraft:trident_in_hand",
        "minecraft:spyglass" => "minecraft:spyglass_in_hand",
        "minecraft:wooden_spear" => "minecraft:wooden_spear_in_hand",
        "minecraft:stone_spear" => "minecraft:stone_spear_in_hand",
        "minecraft:copper_spear" => "minecraft:copper_spear_in_hand",
        "minecraft:iron_spear" => "minecraft:iron_spear_in_hand",
        "minecraft:golden_spear" => "minecraft:golden_spear_in_hand",
        "minecraft:diamond_spear" => "minecraft:diamond_spear_in_hand",
        "minecraft:netherite_spear" => "minecraft:netherite_spear_in_hand",
        _ => item,
    }
}

/// The model an item shows because of the state of its stack, in every slot, frame and hand: a loaded
/// crossbow, wings that are used up and dyed wolf armour (`items/*.json` of the game;
/// `1.21.11-use-icons`, oracle run 52168178421).
pub fn state_model<'a>(
    name: &str,
    stack: &Slot,
    item_name: impl Fn(i32) -> Option<&'a str>,
) -> Option<&'static str> {
    let dyed = |component: &DataComponent| matches!(component, DataComponent::DyedColor(_));
    match name {
        "minecraft:crossbow" => loaded_crossbow_model(name, stack, item_name),
        "minecraft:elytra" if on_last_point(stack, Some(ELYTRA_DAMAGE)) => {
            Some("minecraft:elytra_broken")
        }
        "minecraft:wolf_armor" if stack.added.iter().any(dyed) => Some("minecraft:wolf_armor_dyed"),
        _ => None,
    }
}

/// `max_damage` of the item, from the game's items report.
const ELYTRA_DAMAGE: i32 = 432;

/// What sets the picture of a stack apart from others of its model: the material of its trim, which
/// only armour shows (the item definitions of the game), and a
/// colour of its own. Written behind the model, `minecraft:leather_boots|trim:minecraft:gold|tint:RRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackLook<'a> {
    pub trim: Option<&'a str>,
    pub colour: Option<u32>,
}

/// The material of a stack's trim, whatever item it is.
pub fn trim_material<'a>(
    stack: &Slot,
    lookups: &'a mako_world_v774::RegistryLookups,
) -> Option<&'a str> {
    stack.added.iter().find_map(|component| match component {
        DataComponent::Trim(trim) => match trim.material {
            RegistryHolder::Registry(id) => lookups.name("minecraft:trim_material", id),
            RegistryHolder::Direct(_) => None,
        },
        _ => None,
    })
}

impl<'a> StackLook<'a> {
    pub fn of(
        name: &str,
        stack: &Slot,
        lookups: &'a mako_world_v774::RegistryLookups,
    ) -> StackLook<'a> {
        let armour = ["_helmet", "_chestplate", "_leggings", "_boots"]
            .iter()
            .any(|piece| name.ends_with(piece));
        StackLook {
            trim: trim_material(stack, lookups).filter(|_| armour),
            colour: stack_colour(name, stack, lookups),
        }
    }

    pub fn is_plain(&self) -> bool {
        self.trim.is_none() && self.colour.is_none()
    }
}

impl std::fmt::Display for StackLook<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(trim) = self.trim {
            write!(f, "|trim:{trim}")?;
        }
        match self.colour {
            Some(colour) => write!(f, "|tint:{colour:06x}"),
            None => Ok(()),
        }
    }
}

/// The model of a stack and its look: a potion or tipped arrow with an effect, dyed leather and wolf
/// armour, armour with a trim.
pub fn coloured<'a>(
    name: &'a str,
    stack: &Slot,
    lookups: &mako_world_v774::RegistryLookups,
) -> std::borrow::Cow<'a, str> {
    let mut state = String::new();
    if crate::v774_special_items::write_state(name, stack, lookups, &mut state) {
        return format!("{name}{state}").into();
    }
    let model = state_model(name, stack, |id| lookups.item_name(id)).unwrap_or(name);
    let look = StackLook::of(name, stack, lookups);
    if look.is_plain() {
        model.into()
    } else {
        format!("{model}{look}").into()
    }
}

/// The item and the colour [`coloured`] put into its name.
pub fn split_colour(look: &str) -> (&str, Option<u32>) {
    match look.split_once("|tint:") {
        Some((name, colour)) => (name, u32::from_str_radix(colour, 16).ok()),
        None => (look, None),
    }
}

/// Pushes the quads of an item with the texture in `slot`, those that take the colour of the
/// stack in `colour` (else in the item's own).
pub fn push_item(
    quads: &[MobQuad],
    sprite: &HeldSprite,
    colour: Option<u32>,
    slot: u16,
    brightness: f32,
    mesh: &mut EntityMeshV774,
) {
    let [_, r, g, b] = colour.unwrap_or(sprite.stack_colour).to_be_bytes();
    let colour = [r, g, b].map(|channel| f32::from(channel) / 255.0);
    for run in quads.chunk_by(|a, b| a.part == b.part) {
        let tint = if run[0].part == COLOURED_PART {
            colour
        } else {
            [1.0; 3]
        };
        mesh.push_one_sided(run, slot, [HELD_ATLAS; 2], brightness, tint);
    }
}

/// The colour a potion, a tipped arrow or a piece of leather has of its own.
pub fn stack_colour(
    name: &str,
    stack: &Slot,
    lookups: &mako_world_v774::RegistryLookups,
) -> Option<u32> {
    stack.added.iter().find_map(|component| match component {
        DataComponent::PotionContents(contents)
            if name.ends_with("potion") || name == "minecraft:tipped_arrow" =>
        {
            Some(crate::v774_tooltip::potion_color(contents, lookups))
        }
        DataComponent::DyedColor(rgb)
            if name.starts_with("minecraft:leather_") || name == "minecraft:wolf_armor" =>
        {
            Some(*rgb as u32 & 0xff_ffff)
        }
        _ => None,
    })
}

/// Loads the model of an item for the first person.
pub(crate) fn bake(jar: &mut mako_assets::VersionJar, name: &str) -> Option<HeldSprite> {
    match crate::v774_dynamic_icons::frame_model(name) {
        Some(model) => jar.held_model_v774(&model, HAND_FINEST),
        None => crate::v774_special_items::held_item(jar, name, HAND_FINEST),
    }
}

/// Whether [`coloured`] named a loaded crossbow.
pub fn is_loaded(look: &str) -> bool {
    LOADED.contains(&look)
}

/// Whether [`hand_model`] gave the item a spear's model.
pub fn is_spear(model: &str) -> bool {
    model.ends_with("_spear_in_hand")
}

/// One hand's item and how far its hand is lowered.
#[derive(Debug, Clone, Copy, Default)]
pub struct HandItem<'a> {
    pub name: Option<&'a str>,
    /// How far the hand is lowered by the equip dip, 0 to 1.
    pub lowered: f32,
    /// The item shows the enchantment glint.
    pub glint: bool,
    /// The texture cell of a head and its size.
    pub skull: Option<(u16, [u32; 2])>,
    /// A totem of undying, whatever it looks like: the View model mod has a size for it.
    pub totem: bool,
}

/// Whether the own skin is not drawn: the Invisibility effect or spectator mode. Armour and held
/// items stay.
pub fn own_skin_hidden(invisibility_effect: bool, spectator: bool) -> bool {
    invisibility_effect || spectator
}

/// The one hand that is drawn (`true`: the off hand), when the other is out of sight: a bow or
/// a crossbow in use hides it, and so does a loaded crossbow in the main hand.
fn only_hand(scene: &HandScene<'_>) -> Option<bool> {
    match scene.using {
        Some((off_hand, HandUse::Bow { .. } | HandUse::Crossbow { .. })) => Some(off_hand),
        _ => scene
            .main
            .name
            .is_some_and(|name| LOADED.contains(&name))
            .then_some(false),
    }
}

/// The pose one hand's item is used in.
fn side_using(scene: &HandScene<'_>, off_hand: bool) -> Option<HandUse> {
    let side = if off_hand { scene.off } else { scene.main };
    let loaded = side.name.is_some_and(|name| LOADED.contains(&name));
    // The spin of a riptide launch turns both hands.
    let using = scene
        .using
        .filter(|(in_off_hand, using)| *in_off_hand == off_hand || *using == HandUse::Spin)
        .map(|(_, using)| using)
        // A crossbow that has finished charging rests, though the button is still held.
        .filter(|using| !(loaded && matches!(using, HandUse::Crossbow { .. })));
    // A loaded crossbow in the main hand is held ready to aim.
    using.or_else(|| (!off_hand && loaded).then_some(HandUse::Loaded))
}

/// What the hand needs to know each frame.
pub struct HandScene<'a> {
    pub main: HandItem<'a>,
    pub off: HandItem<'a>,
    /// The main hand is the left one.
    pub left_handed: bool,
    pub skin: (u16, SkinModel),
    /// Whether the right and the left arm have their sleeve.
    pub sleeves: [bool; 2],
    /// The bare arms are not drawn.
    pub invisible: bool,
    pub brightness: f32,
    /// The colour of the light at the eyes, over the brightness.
    pub tint: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub bobbing: Bobbing,
    /// View angle minus lagging angle in degrees: pitch, yaw.
    pub sway: [f32; 2],
    /// The hand an item is in use in (`true`: the off hand) and what the use looks like.
    pub using: Option<(bool, HandUse)>,
    /// What the View model mod does to the hands.
    pub shift: HandShift,
}

/// Where the textures of the item in one hand are pinned on the sheet.
struct Placed {
    name: String,
    times: u32,
    keys: Vec<String>,
    origins: Vec<[u32; 2]>,
}

impl Placed {
    fn holds(&self, name: &str, pool: &SheetPool) -> bool {
        let mut places = self.keys.iter().zip(&self.origins);
        self.name == name && places.all(|(key, &at)| pool.pinned_at(key) == Some(at))
    }
}

/// The display of a left-hand item: the same numbers mirrored (the left hand's own entry in the
/// model, or the right hand's when it has none).
fn left_display(displays: &Displays) -> ItemDisplay {
    displays
        .first_person_left
        .unwrap_or(displays.first_person)
        .mirrored()
}

/// The model of `name`, loaded with `bake` the first time.
fn baked_once<'a>(
    baked: &'a mut HashMap<String, Option<Item>>,
    name: &str,
    bake: &mut impl FnMut(&str) -> Option<HeldSprite>,
) -> Option<&'a mut Item> {
    if !baked.contains_key(name) {
        // A server can give a shield any patterns, each a picture of its own.
        if baked.len() >= MAX_BAKED {
            baked.clear();
        }
        baked.insert(name.to_string(), bake(name).map(Item::new));
    }
    baked.get_mut(name)?.as_mut()
}

/// The place of the item that flies up, after those of the main and the off hand.
const FLYING: usize = 2;

/// Gives back the places of one item's textures, unless another place shows the same item.
fn unpin(placed: &mut [Option<Placed>; 3], hand: usize, pool: &mut SheetPool) {
    let Some(old) = placed[hand].take() else {
        return;
    };
    if placed.iter().flatten().all(|other| other.name != old.name) {
        old.keys.iter().for_each(|key| pool.remove(key));
    }
}

/// Puts the textures of `name` on the sheet, as fine as there is room for, and points its
/// model at them. False when there is no room at all.
fn place(
    placed_hands: &mut [Option<Placed>; 3],
    baked: &mut HashMap<String, Option<Item>>,
    hand: usize,
    name: &str,
    pool: &mut SheetPool,
    uploads: &mut Vec<Upload>,
) -> bool {
    let held = placed_hands[hand].as_ref();
    if !held.is_some_and(|placed| placed.holds(name, pool)) {
        unpin(placed_hands, hand, pool);
        let Some(item) = baked.get(name).and_then(Option::as_ref) else {
            return false;
        };
        let mut times = 1;
        let placed = loop {
            let mut placed = Placed {
                name: name.to_string(),
                times,
                keys: Vec::new(),
                origins: Vec::new(),
            };
            let mut fresh = Vec::new();
            let all = item.rooms(times).enumerate().all(|(part, room)| {
                let key = format!("hand\n{name}\n{part}");
                let Some((at, new)) = pool.pin(&key, room) else {
                    return false;
                };
                placed.keys.push(key);
                placed.origins.push(at);
                fresh.push(new);
                true
            });
            if all {
                let pictures = placed.origins.iter().copied().zip(item.pictures(times));
                let new = pictures.zip(fresh).filter(|(_, new)| *new);
                uploads.extend(new.map(|(upload, _)| upload));
                break placed;
            }
            placed.keys.iter().for_each(|key| pool.remove(key));
            if !item.is_finer(times) {
                return false;
            }
            times *= 2;
        };
        placed_hands[hand] = Some(placed);
    }
    let item = baked.get_mut(name).and_then(Option::as_mut);
    let (Some(item), Some(placed)) = (item, placed_hands[hand].as_ref()) else {
        return false;
    };
    item.lay(placed.times, pool.first(), &placed.origins);
    true
}

fn bare_arm(
    pose: &HandPose,
    shift: Mat4,
    model: SkinModel,
    sleeves: [bool; 2],
    light: Mat3,
    out: &mut Vec<MobQuad>,
) {
    let sleeve = sleeves[usize::from(pose.left)];
    let part = if pose.left {
        PartKind::LeftArm
    } else {
        PartKind::RightArm
    };
    arm_part_quads(
        shift * pose.arm(),
        model,
        part,
        ArmPose::Empty,
        sleeve,
        light,
        out,
    );
}

/// The item that saved the player. It flies up to the eye and away.
struct Flying {
    look: String,
    glint: bool,
    drift: [f32; 2],
    age: u32,
}

#[derive(Default)]
pub struct Hand {
    swing: Swing,
    /// How far into its tick this frame is.
    partial: f32,
    baked: HashMap<String, Option<Item>>,
    placed: [Option<Placed>; 3],
    flying: Option<Flying>,
    /// The name of a raised shield with patterns.
    raised: String,
    heads: WornHeads,
    quads: Vec<MobQuad>,
}

impl Hand {
    /// Starts the blow of one hand.
    pub fn swing(&mut self, off_hand: bool, blow: Blow) {
        self.swing.trigger(off_hand, blow);
    }

    /// Ends a game tick, see [`Swing::tick`].
    pub fn tick(&mut self, held: impl FnOnce(bool) -> Blow) {
        self.swing.tick(held);
        if let Some(flying) = &mut self.flying {
            flying.age += 1;
        }
        self.flying.take_if(|flying| flying.age >= FLIGHT_TICKS);
    }

    /// The item with this look saved the player. `drift` is how far it flies next to the middle,
    /// -1 to 1 to the right and up. It takes the place of one that still flies.
    pub fn fly(&mut self, look: String, glint: bool, drift: [f32; 2]) {
        self.flying = Some(Flying {
            look,
            glint,
            drift,
            age: 0,
        });
    }

    pub fn set_partial(&mut self, partial: f32) {
        self.partial = partial;
    }

    /// How far the swing of one hand is, 0 to 1.
    pub fn swing_progress(&self, off_hand: bool) -> f32 {
        self.swing.progress(off_hand, self.partial)
    }

    /// Forgets the baked held items, so a resource reload bakes them again.
    pub(crate) fn forget_items(&mut self, pool: &mut SheetPool) {
        self.baked.clear();
        for place in 0..self.placed.len() {
            unpin(&mut self.placed, place, pool);
        }
    }

    /// The head that an item in a hand is drawn as. Its look says so and not its name: a stick can
    /// have the look of a head (`1.21.11-item-models/hand_off`, picture `o13`, run 52178169998).
    pub fn head(
        &mut self,
        look: &str,
        mut bake: impl FnMut(&str) -> Option<HeldSprite>,
    ) -> Option<HeadKind> {
        let (name, _) = split_colour(hand_model(look));
        let item = baked_once(&mut self.baked, name, &mut bake)?;
        HeadKind::of_special(&item.sprite.special.as_ref()?.kind)
    }

    /// Fills `mesh` with the arms that hold a map and returns the matrix of the map's own
    /// space (128 pixels, y up, z toward the viewer) and the off hand's textures to write. With
    /// `two_handed` (nothing in the off hand) both arms hold the map; otherwise the right arm
    /// is bare under a smaller map and the off hand's item is drawn as usual.
    pub(crate) fn fill_map(
        &mut self,
        scene: &HandScene<'_>,
        two_handed: bool,
        pool: &mut SheetPool,
        mut bake: impl FnMut(&str) -> Option<HeldSprite>,
        mesh: &mut EntityMeshV774,
    ) -> (Mat4, Vec<Upload>) {
        mesh.clear();
        mesh.set_light_tint(Some(scene.tint));
        self.quads.clear();
        let pose = HandPose {
            left: scene.left_handed,
            swing: self.swing_progress(false),
            pitch: scene.pitch,
            bobbing: scene.bobbing,
            lowered: scene.main.lowered,
            sway: scene.sway,
            ..HandPose::default()
        };
        let light = pose.light(scene.yaw);
        let shift = scene.shift.matrix(scene.left_handed, false, false);
        let (slot, model) = scene.skin;
        if !two_handed {
            let mut uploads = Vec::new();
            self.fill_side(scene, true, pool, &mut uploads, &mut bake, mesh);
            self.quads.clear();
            if !scene.invisible {
                bare_arm(&pose, shift, model, scene.sleeves, light, &mut self.quads);
                mesh.push(&self.quads, false, slot, [64, 64], scene.brightness, false);
            }
            return (shift * pose.map_one_handed(), uploads);
        }
        let arms = pose.map_arms();
        for ((matrix, part), sleeve) in [
            (arms.right, PartKind::RightArm),
            (arms.left, PartKind::LeftArm),
        ]
        .into_iter()
        .zip(scene.sleeves)
        .filter(|_| !scene.invisible)
        {
            arm_part_quads(
                shift * matrix,
                model,
                part,
                ArmPose::Holding,
                sleeve,
                light,
                &mut self.quads,
            );
        }
        mesh.push(&self.quads, false, slot, [64, 64], scene.brightness, false);
        (shift * pose.map(), Vec::new())
    }

    /// Fills `mesh` with both hands and returns the item textures that have to be written to
    /// the sheet, where `pool` holds their places. `bake` loads an item the first time it is
    /// held.
    pub(crate) fn fill(
        &mut self,
        scene: &HandScene<'_>,
        pool: &mut SheetPool,
        mut bake: impl FnMut(&str) -> Option<HeldSprite>,
        mesh: &mut EntityMeshV774,
    ) -> Vec<Upload> {
        mesh.clear();
        mesh.set_light_tint(Some(scene.tint));
        let mut uploads = Vec::new();
        let only = only_hand(scene);
        // The off hand first: it is drawn behind the main hand.
        for hand in [1usize, 0] {
            if only.is_some_and(|off_hand| off_hand != (hand == 1)) {
                continue;
            }
            self.fill_side(scene, hand == 1, pool, &mut uploads, &mut bake, mesh);
        }
        uploads
    }

    /// Adds the item that flies up to what [`Self::fill`] left in `mesh`. `light` turns its sides
    /// into the world.
    pub(crate) fn fill_flying(
        &mut self,
        light: Mat3,
        aspect: f32,
        pool: &mut SheetPool,
        mut bake: impl FnMut(&str) -> Option<HeldSprite>,
        mesh: &mut EntityMeshV774,
    ) -> Vec<Upload> {
        let mut uploads = Vec::new();
        let Some(flying) = &self.flying else {
            unpin(&mut self.placed, FLYING, pool);
            return uploads;
        };
        let (name, colour) = split_colour(&flying.look);
        if baked_once(&mut self.baked, name, &mut bake).is_none()
            || !place(
                &mut self.placed,
                &mut self.baked,
                FLYING,
                name,
                pool,
                &mut uploads,
            )
        {
            return uploads;
        }
        let Some(item) = self.baked.get(name).and_then(Option::as_ref) else {
            return uploads;
        };
        let sprite = &item.sprite;
        let [right, up] = flying.drift;
        let age = flying.age as f32 + self.partial;
        let at = flying_item(age, [right * DRIFT * aspect, up * DRIFT]);
        self.quads.clear();
        for (displays, quads) in sprite.parts() {
            let matrix = at * display_matrix(&displays.fixed);
            held_quads(matrix, quads, HELD_ATLAS as f32, light, &mut self.quads);
        }
        mesh.set_light_tint(None);
        push_item(&self.quads, sprite, colour, pool.first(), 1.0, mesh);
        if flying.glint {
            mesh.push_item_glint(
                &self.quads,
                &sprite.textures,
                crate::v774_game::entities::glint_slot(),
            );
        }
        uploads
    }

    fn fill_side(
        &mut self,
        scene: &HandScene<'_>,
        off_hand: bool,
        pool: &mut SheetPool,
        uploads: &mut Vec<Upload>,
        bake: &mut impl FnMut(&str) -> Option<HeldSprite>,
        mesh: &mut EntityMeshV774,
    ) {
        let hand = usize::from(off_hand);
        let side = if off_hand { scene.off } else { scene.main };
        let using = side_using(scene, off_hand).or_else(|| self.swing.stab(off_hand, self.partial));
        let item = side.name.filter(|name| !name.is_empty());
        let left = off_hand != scene.left_handed;
        let pose = HandPose {
            left,
            swing: self.swing_progress(off_hand),
            pitch: scene.pitch,
            bobbing: scene.bobbing,
            lowered: side.lowered,
            sway: scene.sway,
            using: using.unwrap_or_default(),
            ..HandPose::default()
        };
        let light = pose.light(scene.yaw);
        let shift = scene.shift.matrix(left, off_hand, side.totem);
        self.quads.clear();
        // A shield with patterns is the raised one with the same patterns.
        let state = item.and_then(|name| name.strip_prefix(SHIELD));
        let state = state.filter(|state| state.starts_with('|') && using == Some(HandUse::Block));
        if let Some(state) = state {
            self.raised.clear();
            self.raised.push_str(SHIELD_RAISED);
            self.raised.push_str(state);
        }
        let item = item.map(|name| match (state, using) {
            (Some(_), _) => self.raised.as_str(),
            (_, Some(using)) => use_model(name, using).unwrap_or_else(|| hand_model(name)),
            _ => hand_model(name),
        });
        let (item, colour) = match item.map(split_colour) {
            Some((name, colour)) => (Some(name), colour),
            None => (None, None),
        };
        let item = item.filter(|name| baked_once(&mut self.baked, name, bake).is_some());
        let item =
            item.filter(|name| place(&mut self.placed, &mut self.baked, hand, name, pool, uploads));
        let held_item = item.and_then(|name| self.baked.get(name)?.as_ref());
        let Some(held_item) = held_item else {
            // A bare main hand shows the arm; a bare off hand shows nothing.
            if !off_hand && !scene.invisible {
                let (slot, model) = scene.skin;
                bare_arm(&pose, shift, model, scene.sleeves, light, &mut self.quads);
                mesh.push(&self.quads, false, slot, [64, 64], scene.brightness, false);
            }
            return;
        };
        let sprite = &held_item.sprite;
        let held = shift * pose.item_modern();
        let placed = |displays: &Displays| -> Mat4 {
            let display = if left {
                left_display(displays)
            } else {
                displays.first_person
            };
            held * display_matrix(&display)
        };
        let matrix = placed(&sprite.displays());
        let special = sprite.special.as_ref();
        if let Some(kind) = special.and_then(|s| HeadKind::of_special(&s.kind)) {
            let Some((slot, tex)) = side.skull else {
                return;
            };
            self.heads
                .hand_quads(kind, matrix, light, tex, &mut self.quads);
            mesh.push(&self.quads, false, slot, tex, scene.brightness, false);
            return;
        }
        if sprite.special.as_ref().is_some_and(|s| s.kind == "trident") {
            held_trident_quads(matrix, light, HELD_ATLAS as f32, &mut self.quads);
            let from = held_item.origin().map(|c| c / HELD_ATLAS as f32);
            for uv in self.quads.iter_mut().flat_map(|quad| &mut quad.uvs) {
                *uv = [uv[0] + from[0], uv[1] + from[1]];
            }
        } else {
            // Every model of a composite has its own place in the hand.
            for (displays, quads) in sprite.parts() {
                let matrix = placed(&displays);
                let before = self.quads.len();
                held_quads(matrix, quads, HELD_ATLAS as f32, light, &mut self.quads);
                // The real client leaves out the sides turned away, which show through leaves
                // (`1.21.11-shots-held-tints/01_hand`, oracle run 52131077166). A mirrored model
                // shows the inside of its far sides (`1.21.11-item-mirrored`, run 52354411626).
                let mut index = 0;
                self.quads.retain(|quad| {
                    index += 1;
                    let [corner, right, _, down] = quad.corners;
                    index <= before || (right - corner).cross(down - corner).dot(corner) > 0.0
                });
            }
        }
        push_item(
            &self.quads,
            sprite,
            colour,
            pool.first(),
            scene.brightness,
            mesh,
        );
        if side.glint {
            mesh.push_item_glint(
                &self.quads,
                &sprite.textures,
                crate::v774_game::entities::glint_slot(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_assets::{HeldModel, HeldQuad, HeldTexture, Image, ItemDisplay};

    use super::*;

    fn sprite() -> HeldSprite {
        HeldSprite {
            textures: Default::default(),
            model: HeldModel {
                quads: vec![HeldQuad {
                    corners: [
                        [0.0, 1.0, 0.5],
                        [1.0, 1.0, 0.5],
                        [1.0, 0.0, 0.5],
                        [0.0, 0.0, 0.5],
                    ],
                    uv: [[1.0, 1.0], [17.0, 1.0], [17.0, 17.0], [1.0, 17.0]],
                    normal: [0.0, 0.0, 1.0],
                    tint: 255,
                }],
                block: false,
                frame_turned: false,
                third_person: ItemDisplay::default(),
                first_person: ItemDisplay::default(),
                head: ItemDisplay::default(),
            },
            special: None,
            first_person_left: None,
            contexts: Box::default(),
            stack_colour: 0xff_ffff,
            more: Vec::new(),
            atlas: Image {
                width: HELD_ATLAS,
                height: HELD_ATLAS,
                rgba: vec![255; (HELD_ATLAS * HELD_ATLAS * 4) as usize],
            },
        }
    }

    fn pool() -> SheetPool {
        SheetPool::new(0, 64)
    }

    /// A stick whose texture has `side` texels, each column with a value of its own.
    fn fine(side: u32) -> HeldSprite {
        let mut sprite = sprite();
        let width = 6 * (side + 2);
        let mut rgba = vec![0; (width * width * 4) as usize];
        for y in 0..side {
            for x in 0..side {
                let at = (((y + 1) * width + x + 1) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[(x % 251) as u8, 0, 0, 255]);
            }
        }
        sprite.atlas = Image {
            width,
            height: width,
            rgba,
        };
        sprite.textures = [HeldTexture {
            name: "item/stick".to_string(),
            at: [1.0; 2],
            span: side as f32,
        }]
        .into();
        let far = side as f32 + 1.0;
        sprite.model.quads[0].uv = [[1.0, 1.0], [far, 1.0], [far, far], [1.0, far]];
        sprite
    }

    fn scene(item: Option<&str>) -> HandScene<'_> {
        HandScene {
            main: HandItem {
                name: item,
                lowered: 0.0,
                glint: false,
                skull: None,
                totem: false,
            },
            off: HandItem::default(),
            left_handed: false,
            skin: (3, SkinModel::Classic),
            sleeves: [true; 2],
            invisible: false,
            brightness: 1.0,
            tint: [1.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            bobbing: Bobbing::default(),
            sway: [0.0; 2],
            using: None,
            shift: HandShift::default(),
        }
    }

    /// The slot of a raised shield looks like that of a lowered one (`1.21.11-model-use/01_shield`,
    /// oracle run 52156907421), and neither model has an icon under its own name.
    #[test]
    fn the_slot_keeps_the_icon_of_a_shield_and_a_trident_in_use() {
        assert_eq!(use_icon(SHIELD, HandUse::Block), None);
        assert_eq!(use_icon(TRIDENT, HandUse::Trident { drawn: 5.0 }), None);
        let drawn = HandUse::Bow { drawn: 20.0 };
        assert_eq!(use_icon(BOW, drawn), Some("minecraft:bow_pulling_2"));
    }

    const FIST: Blow = Blow {
        ticks: SWING_TICKS,
        stabs: false,
    };

    /// The sword of `1.21.11-shots-blow/a_sword` (oracle run 52319286457): clicks in ticks 71, 73, 75
    /// and 77, read as the ticks from the first frame that moves.
    #[test]
    fn blows_start_a_tick_after_the_click_like_the_recorded_ones() {
        let mut swing = Swing::default();
        let recorded = [
            (71, 0.52, 0.0),
            (72, 0.34, 0.34),
            (73, 0.52, 1.52),
            (74, 0.46, 2.46),
            // The click of tick 75 counts: the rest of the blow runs in this one tick.
            (75, 0.22, 3.72),
            (75, 0.5, 4.6),
            (76, 0.32, 0.32),
            (77, 0.6, 1.6),
            (80, 0.56, 4.56),
            (81, 0.84, 5.84),
            (82, 0.38, 0.0),
        ];
        for tick in 70..90 {
            if [71, 73, 75, 77].contains(&tick) {
                swing.trigger(false, FIST);
            }
            swing.tick(|_| FIST);
            for (_, partial, ticks) in recorded.iter().filter(|(at, ..)| *at == tick) {
                let ours = swing.progress(false, *partial) * 6.0;
                assert!((ours - ticks).abs() < 0.12, "{tick} {partial}: {ours}");
                assert_eq!(swing.progress(true, *partial), 0.0);
            }
        }
    }

    #[test]
    fn a_stab_takes_the_time_of_the_item_in_the_hand() {
        let stab = Blow {
            ticks: 23,
            stabs: true,
        };
        let mut swing = Swing::default();
        swing.trigger(true, stab);
        assert_eq!(swing.stab(true, 0.0), None);
        for _ in 0..11 {
            swing.tick(|off_hand| if off_hand { stab } else { FIST });
        }
        let Some(HandUse::Stab { progress }) = swing.stab(true, 0.5) else {
            panic!("no stab");
        };
        assert!((progress - 9.5 / 23.0).abs() < 1e-5, "{progress}");
        assert_eq!(swing.stab(false, 0.5), None);
        // Another item came into the hand: no stab any more.
        swing.tick(|_| FIST);
        assert_eq!(swing.stab(true, 0.5), None);
    }

    #[test]
    fn an_empty_hand_draws_the_arm_with_its_sleeve() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let upload = hand.fill(
            &scene(None),
            &mut pool(),
            |_| panic!("nothing to bake"),
            &mut mesh,
        );
        assert!(upload.is_empty());
        assert_eq!(mesh.quad_count(), 12);
    }

    /// The own arm shows its sleeve only while Skin Customization has it on, and a map both arms'.
    #[test]
    fn a_sleeve_that_is_off_is_not_drawn() {
        for (item, sleeves, sides) in [
            (None, [false, true], 6),
            (None, [true, false], 12),
            (Some("minecraft:filled_map"), [false, true], 18),
            (Some("minecraft:filled_map"), [false; 2], 12),
        ] {
            let mut mesh = EntityMeshV774::default();
            let scene = HandScene {
                sleeves,
                ..scene(item)
            };
            if item.is_some() {
                Hand::default().fill_map(&scene, true, &mut pool(), |_| None, &mut mesh);
            } else {
                Hand::default().fill(&scene, &mut pool(), |_| None, &mut mesh);
            }
            assert_eq!(mesh.quad_count(), sides, "{item:?} {sleeves:?}");
        }
    }

    #[test]
    fn an_invisible_player_shows_no_bare_arm() {
        assert!(!own_skin_hidden(false, false));
        assert!(own_skin_hidden(true, false) && own_skin_hidden(false, true));
        let mut mesh = EntityMeshV774::default();
        let hidden = HandScene {
            invisible: true,
            ..scene(None)
        };
        Hand::default().fill(&hidden, &mut pool(), |_| None, &mut mesh);
        assert_eq!(mesh.quad_count(), 0);
    }

    #[test]
    fn a_held_item_replaces_the_arm_and_uploads_its_texture_once() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut pool = pool();
        let stick = scene(Some("minecraft:stick"));
        let uploads = hand.fill(&stick, &mut pool, |_| Some(sprite()), &mut mesh);
        assert_eq!(uploads.len(), 1);
        assert_eq!(mesh.quad_count(), 1);
        let again = hand.fill(&stick, &mut pool, |_| panic!("cached"), &mut mesh);
        assert!(again.is_empty());
        assert_eq!(mesh.quad_count(), 1);
    }

    /// A pack's finer texture reaches the sheet with all of its texels, up to [`HAND_FINEST`].
    #[test]
    fn a_fine_item_texture_is_written_in_its_own_size_in_both_hands() {
        for side in [16, 32, 64, 128, 256] {
            let mut hand = Hand::default();
            let mut mesh = EntityMeshV774::default();
            let mut scene = scene(Some("minecraft:stick"));
            scene.off.name = Some("minecraft:apple");
            let uploads = hand.fill(&scene, &mut pool(), |_| Some(fine(side)), &mut mesh);
            let sizes: Vec<_> = uploads.iter().map(|(_, i)| [i.width, i.height]).collect();
            assert_eq!(sizes, [[side + 2; 2]; 2], "{side}");
            let (_, image) = &uploads[0];
            let texel = (((side + 2) + side) * 4) as usize;
            assert_eq!(image.rgba[texel], ((side - 1) % 251) as u8, "{side}");
        }
    }

    #[test]
    fn a_hand_gives_its_places_back_when_it_takes_another_item() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut pool = pool();
        let mut bake = |_: &str| Some(fine(64));
        for name in ["minecraft:stick", "minecraft:apple"] {
            hand.fill(&scene(Some(name)), &mut pool, &mut bake, &mut mesh);
        }
        assert_eq!(pool.pinned_at("hand\nminecraft:stick\n0"), None);
        assert!(pool.pinned_at("hand\nminecraft:apple\n0").is_some());
        hand.forget_items(&mut pool);
        assert_eq!(pool.pinned_at("hand\nminecraft:apple\n0"), None);
    }

    #[test]
    fn an_item_without_a_model_falls_back_to_the_arm() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        hand.fill(
            &scene(Some("minecraft:chest")),
            &mut pool(),
            |_| None,
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), 12);
    }

    #[test]
    fn a_new_held_item_bakes_once_and_reuploads_when_swapped_back() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut bakes = 0;
        let mut pool = pool();
        for item in [
            "minecraft:stick",
            "minecraft:bow",
            "minecraft:stick",
            "minecraft:stick",
        ] {
            hand.fill(
                &scene(Some(item)),
                &mut pool,
                |_| {
                    bakes += 1;
                    Some(sprite())
                },
                &mut mesh,
            );
        }
        assert_eq!(bakes, 2);
    }

    #[test]
    fn a_held_item_that_changes_its_colour_every_tick_is_baked_and_uploaded_once() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let (mut bakes, mut uploads) = (0, 0);
        let mut pool = pool();
        for colour in 0..100 {
            let name = format!("minecraft:potion|tint:{colour:06x}");
            let bake = |_: &str| {
                bakes += 1;
                Some(sprite())
            };
            uploads += hand
                .fill(&scene(Some(&name)), &mut pool, bake, &mut mesh)
                .len();
            assert_eq!(mesh.quad_count(), 1);
        }
        assert_eq!((bakes, uploads, hand.baked.len()), (1, 1, 1));
    }

    #[test]
    fn a_drawn_bow_and_a_loaded_crossbow_leave_the_other_hand_out() {
        let mut hands = scene(Some("minecraft:bow"));
        hands.off.name = Some("minecraft:torch");
        assert_eq!(only_hand(&hands), None);
        hands.using = Some((false, HandUse::Bow { drawn: 4.0 }));
        assert_eq!(only_hand(&hands), Some(false));
        hands.using = Some((
            true,
            HandUse::Crossbow {
                drawn: 4.0,
                charge: 25.0,
            },
        ));
        assert_eq!(only_hand(&hands), Some(true));
        hands.using = Some((false, HandUse::Block));
        assert_eq!(only_hand(&hands), None);
        hands.main.name = Some("minecraft:crossbow_arrow");
        assert_eq!(only_hand(&hands), Some(false));
    }

    #[test]
    fn an_item_in_use_shows_the_model_its_definition_picks() {
        let crossbow = |drawn| HandUse::Crossbow {
            drawn,
            charge: 25.0,
        };
        for (drawn, model) in [(14.0, "0"), (14.5, "1"), (25.0, "2")] {
            assert_eq!(
                use_model("minecraft:crossbow", crossbow(drawn)),
                Some(format!("minecraft:crossbow_pulling_{model}").as_str())
            );
        }
        let brush = |remaining| use_model("minecraft:brush", HandUse::Brush { remaining });
        assert_eq!(brush(200.0), None);
        assert_eq!(brush(198.0), Some("minecraft:brush_brushing_2"));
        assert_eq!(
            use_model("minecraft:goat_horn", HandUse::Horn),
            Some("minecraft:tooting_goat_horn")
        );
        assert_eq!(use_model("minecraft:apple", HandUse::Horn), None);
    }

    #[test]
    fn a_crossbow_charged_while_the_button_is_held_rests_in_the_off_hand() {
        let mut scene = scene(None);
        scene.off = HandItem {
            glint: false,
            skull: None,
            name: Some("minecraft:crossbow_arrow"),
            lowered: 0.0,
            totem: false,
        };
        scene.using = Some((
            true,
            HandUse::Crossbow {
                drawn: 30.0,
                charge: 25.0,
            },
        ));
        assert_eq!(side_using(&scene, true), None);
        assert_eq!(only_hand(&scene), Some(true));
        scene.main = scene.off;
        scene.using = scene.using.map(|(_, using)| (false, using));
        assert_eq!(side_using(&scene, false), Some(HandUse::Loaded));
    }

    #[test]
    fn a_skin_change_neither_bakes_nor_uploads_the_held_item() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut pool = pool();
        hand.fill(
            &scene(Some("minecraft:stick")),
            &mut pool,
            |_| Some(sprite()),
            &mut mesh,
        );
        let mut other = scene(Some("minecraft:stick"));
        other.skin = (9, SkinModel::Slim);
        let again = hand.fill(&other, &mut pool, |_| panic!("cached"), &mut mesh);
        assert!(again.is_empty());
        // Without an item the new skin slot is used and nothing is baked.
        let mut bare = scene(None);
        bare.skin = (9, SkinModel::Slim);
        let none = hand.fill(&bare, &mut pool, |_| panic!("nothing"), &mut mesh);
        assert!(none.is_empty());
        assert_eq!(mesh.quad_count(), 12);
    }

    /// `special_main` and `special_off`, oracle run 52185731957: a head shows at the lower edge.
    #[test]
    fn a_head_is_drawn_from_its_own_model_in_both_hands() {
        let mut scene = scene(Some("minecraft:player_head"));
        scene.main.skull = Some((70, [64, 64]));
        scene.off = HandItem {
            name: Some("minecraft:zombie_head"),
            skull: Some((71, [64, 64])),
            ..HandItem::default()
        };
        let bake = |name: &str| {
            let kind = match name {
                "minecraft:player_head" => "player_head",
                _ => "head:zombie",
            };
            let mut head = sprite();
            head.model.quads.clear();
            head.special = Some(mako_assets::SpecialItem {
                kind: kind.to_string(),
                ground: ItemDisplay::default(),
                fixed: ItemDisplay::default(),
                gui: ItemDisplay::default(),
                on_shelf: ItemDisplay::default(),
            });
            Some(head)
        };
        let mut hand = Hand::default();
        // The look decides, whatever the item is called.
        let head = |look: &str| hand.head(look, bake);
        assert_eq!(
            ["minecraft:player_head", "mako:skull"].map(head),
            [Some(HeadKind::Player), Some(HeadKind::Zombie)]
        );
        assert_eq!(hand.head("minecraft:stick", |_| Some(sprite())), None);
        let mut mesh = EntityMeshV774::default();
        let uploads = hand.fill(&scene, &mut pool(), bake, &mut mesh);
        assert!(uploads.is_empty());
        // A player's head has its hat around it.
        assert_eq!(mesh.quad_count(), 12 + 6);
    }

    /// The shader draws only quads whose corners go round clockwise as the eye sees them.
    #[test]
    fn a_mirrored_item_shows_sides_that_are_drawn() {
        for (scale, normal) in [(1.0, 1.0), (-1.0, -1.0)] {
            for left_handed in [false, true] {
                let mut slab = sprite();
                let mut back = slab.model.quads[0];
                back.corners.reverse();
                back.normal = back.normal.map(|v| -v);
                back.corners = back.corners.map(|[x, y, z]| [x, y, z - 0.1]);
                slab.model.quads.push(back);
                slab.model.first_person.scale[0] *= scale;
                let front = slab.model.quads[0].normal;
                let mut scene = scene(Some("minecraft:stick"));
                scene.left_handed = left_handed;
                let mut hand = Hand::default();
                let mut mesh = EntityMeshV774::default();
                hand.fill(&scene, &mut pool(), |_| Some(slab.clone()), &mut mesh);
                assert_eq!(hand.quads.len(), 1);
                let [corner, right, _, down] = hand.quads[0].corners;
                assert!((right - corner).cross(down - corner).dot(corner) > 0.0);
                // The side toward the eye, and of a mirrored one the inside of the other.
                let toward = -hand.quads[0].normal.dot(corner).signum();
                assert_eq!((toward, front[2].abs()), (normal, 1.0));
            }
        }
    }

    #[test]
    fn the_off_hand_draws_its_item_in_its_own_place_and_nothing_when_empty() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut scene = scene(Some("minecraft:stick"));
        scene.off = HandItem {
            name: Some("minecraft:torch"),
            lowered: 0.0,
            glint: false,
            skull: None,
            totem: false,
        };
        let mut pool = pool();
        let uploads = hand.fill(&scene, &mut pool, |_| Some(sprite()), &mut mesh);
        assert_eq!(uploads.len(), 2);
        assert_ne!(uploads[0].0, uploads[1].0);
        assert_eq!(mesh.quad_count(), 2);
        scene.off = HandItem::default();
        hand.fill(&scene, &mut pool, |_| Some(sprite()), &mut mesh);
        assert_eq!(mesh.quad_count(), 1);
    }

    #[test]
    fn the_item_that_saved_the_player_flies_for_forty_ticks() {
        let mut hand = Hand::default();
        let mut pool = pool();
        let mut drawn = |hand: &mut Hand| {
            let mut mesh = EntityMeshV774::default();
            let uploads = hand.fill_flying(
                Mat3::IDENTITY,
                1.0,
                &mut pool,
                |_| Some(sprite()),
                &mut mesh,
            );
            (mesh.quad_count(), uploads.len())
        };
        let blow = Blow {
            ticks: 6,
            stabs: false,
        };
        let tick = |hand: &mut Hand| hand.tick(|_| blow);
        assert_eq!(drawn(&mut hand), (0, 0));
        hand.fly("minecraft:totem_of_undying".into(), false, [0.5, -0.5]);
        assert_eq!(drawn(&mut hand), (1, 1));
        for _ in 1..FLIGHT_TICKS {
            tick(&mut hand);
            assert_eq!(drawn(&mut hand), (1, 0));
        }
        // A second one starts from the beginning.
        hand.fly("minecraft:stick".into(), false, [0.0; 2]);
        assert_eq!(drawn(&mut hand), (1, 1));
        for _ in 0..FLIGHT_TICKS {
            tick(&mut hand);
        }
        assert_eq!(drawn(&mut hand), (0, 0));
        assert!(hand.placed[FLYING].is_none());
    }

    #[test]
    fn a_small_totem_stays_at_its_side_and_other_items_keep_their_size() {
        // The middle and the width of the item in the off hand.
        let drawn = |totem, shift| {
            let mut hand = Hand::default();
            let mut scene = scene(None);
            scene.shift = shift;
            scene.off = HandItem {
                name: Some("minecraft:totem_of_undying"),
                totem,
                ..HandItem::default()
            };
            let mut mesh = EntityMeshV774::default();
            // Only the off hand: the main hand clears its quads.
            hand.fill_side(
                &scene,
                true,
                &mut pool(),
                &mut Vec::new(),
                &mut |_| Some(sprite()),
                &mut mesh,
            );
            let x: Vec<f32> = hand
                .quads
                .iter()
                .flat_map(|quad| quad.corners.map(|corner| corner.x))
                .collect();
            let low = x.iter().copied().fold(f32::MAX, f32::min);
            let high = x.iter().copied().fold(f32::MIN, f32::max);
            ((low + high) / 2.0, high - low)
        };
        let small = HandShift {
            totem_size: 0.5,
            ..HandShift::default()
        };
        let (at, wide) = drawn(true, HandShift::default());
        assert!(at < -0.2 && wide > 0.0, "{at} {wide}");
        assert_eq!(drawn(false, small), (at, wide));
        let (small_at, small_wide) = drawn(true, small);
        assert!((small_wide - wide / 2.0).abs() < 1e-5);
        assert!(small_at < -0.2, "{small_at}");
    }

    #[test]
    fn a_left_handed_player_holds_the_main_item_on_the_left() {
        let middle = |left_handed| {
            let mut hand = Hand::default();
            let mut mesh = EntityMeshV774::default();
            let mut scene = scene(None);
            scene.left_handed = left_handed;
            hand.fill(&scene, &mut pool(), |_| None, &mut mesh);
            let corners: Vec<f32> = hand
                .quads
                .iter()
                .flat_map(|quad| quad.corners.map(|corner| corner.x))
                .collect();
            corners.iter().sum::<f32>() / corners.len() as f32
        };
        assert!(middle(false) > 0.2);
        assert!(middle(true) < -0.2);
    }

    #[test]
    fn a_raised_shield_is_baked_as_its_own_model() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut scene = scene(Some("minecraft:shield"));
        let mut names = Vec::new();
        let mut pool = pool();
        hand.fill(
            &scene,
            &mut pool,
            |name| {
                names.push(name.to_string());
                Some(sprite())
            },
            &mut mesh,
        );
        scene.using = Some((false, HandUse::Block));
        hand.fill(
            &scene,
            &mut pool,
            |name| {
                names.push(name.to_string());
                Some(sprite())
            },
            &mut mesh,
        );
        assert_eq!(names, ["minecraft:shield", "minecraft:shield_blocking"]);
    }
}
