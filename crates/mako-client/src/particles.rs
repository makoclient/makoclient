use std::collections::HashMap;
use std::sync::Arc;

use mako_mods::HitParticles;
use mako_particles::firework;
use mako_particles::living::{self, Body};
use mako_particles::noises::Noise;
use mako_particles::spawn::{BLOCK_CRACK, BLOCK_DUST, ITEM_CRACK, SLIME, SNOWBALL};
use mako_particles::spawns::Spawn;
use mako_particles::world_events;
use mako_particles::{BlockTexture, ParticleSystem, Setting, Sprite};
use mako_physics::{JavaRandom, Player};
use mako_protocol::play::particle::Particle as ParticlePacket;
use mako_render::BlockTiles;
use mako_render::biome_colors::{self, Kind};
use mako_world::blocks::{render_tables, tint};
use mako_world::inventory::Effects;
use mako_world::model_state;
use mako_world::{BlockState, EntityKind, SLOT_HELD, World, mob_size, object_size};

use crate::ambient::rains_on;
use crate::animation::Animator;
use crate::debug_screen::hitbox_size;
use crate::entity_particles::{self, touches_water};
use crate::fed::Fed;
use crate::items::{ItemIcons, ParticleIcon, potion_color};

const ANIMATION_CRITICAL: u8 = 4;
const ANIMATION_MAGIC_CRITICAL: u8 = 5;
const FIREWORK_VOLUME: f32 = 20.0;
const FIREWORK_FAR_SQUARED: f64 = 256.0;
const CRITICAL_EMITTER_CAP: usize = 256;
const OWN_HIT_SLOTS: usize = 4;
const OWN_HIT_TICKS: u8 = 20;
const PLAIN_CRIT: u8 = 1;
const MAGIC_CRIT: u8 = 2;
const BLINDNESS: u8 = 15;
const GRASS_BLOCK: u16 = 2;
const SHARPNESS: i16 = 16;
const SMITE: i16 = 17;
const BANE_OF_ARTHROPODS: i16 = 18;

#[derive(Debug, Clone, PartialEq)]
pub enum ParticleEvent {
    Packet(ParticlePacket),
    World {
        id: i32,
        position: [i32; 3],
        data: i32,
    },
    Explosion {
        center: [f32; 3],
        radius: f32,
        blocks: Vec<(i32, i32, i32)>,
    },
    Status {
        entity: i32,
        status: i8,
    },
    Animation {
        entity: i32,
        kind: u8,
    },
    Note {
        position: [i32; 3],
        note: u8,
    },
    Firework {
        entity: i32,
        at: [f64; 3],
        tag: Option<Arc<[u8]>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FireworkCue {
    pub name: &'static str,
    pub at: [f64; 3],
    pub volume: f32,
    pub pitch: f32,
}

const META_POTION_COLOUR: usize = 7;
const META_POTION_AMBIENT: usize = 8;
const FLAG_INVISIBLE: u8 = 0x20;
const PLAYER_WIDTH: f32 = 0.6;
const PLAYER_EYE: f64 = 1.62;
const PLAYER_HEIGHT: f32 = 1.8;
const SNEAK_EYE_DROP: f64 = 0.08;
const FLAG_SNEAKING: u8 = 0x02;
const ITEM_SNOWBALL: u16 = 332;
const ITEM_SLIME_BALL: u16 = 341;
const ITEM_EGG: u16 = 344;
const ITEM_POTION: u16 = 373;
const ITEM_EYE_OF_ENDER: u16 = 381;
const OBJECT_EGG: u8 = 62;
const EAT_CRACKS: usize = 5;
const EAT_TICKS: i32 = 25;
const EAT_INTERVAL: i32 = 4;

const POTION_COLOURS: [(u8, i32); 23] = [
    (1, 0x7cafc6),
    (2, 0x5a6c81),
    (3, 0xd9c043),
    (4, 0x4a4217),
    (5, 0x932423),
    (6, 0xf82423),
    (7, 0x430a09),
    (8, 0x786297),
    (9, 0x551d4a),
    (10, 0xcd5cab),
    (11, 0x99453a),
    (12, 0xe49a3a),
    (13, 0x2e5299),
    (14, 0x7f8392),
    (15, 0x1f1f23),
    (16, 0x1f1fa1),
    (17, 0x587653),
    (18, 0x484d48),
    (19, 0x4e9331),
    (20, 0x352a27),
    (21, 0xf87d23),
    (22, 0x2552a5),
    (23, 0xf82423),
];

pub fn potion_colour(effects: &Effects) -> i32 {
    let (mut sum, mut count) = ([0.0f32; 3], 0.0f32);
    for effect in effects.iter().filter(|effect| effect.duration > 0) {
        let Some(&(_, colour)) = POTION_COLOURS.iter().find(|(id, _)| *id == effect.id) else {
            continue;
        };
        for _ in 0..=i32::from(effect.amplifier.max(0)) {
            sum[0] += ((colour >> 16) & 0xff) as f32 / 255.0;
            sum[1] += ((colour >> 8) & 0xff) as f32 / 255.0;
            sum[2] += (colour & 0xff) as f32 / 255.0;
            count += 1.0;
        }
    }
    if count == 0.0 {
        return 0;
    }
    let channel = |v: f32| (v / count * 255.0) as i32;
    (channel(sum[0]) << 16) | (channel(sum[1]) << 8) | channel(sum[2])
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OwnPotion {
    pub colour: i32,
    pub ambient: bool,
    pub invisible: bool,
}

#[derive(Debug, Clone, Copy)]
struct Eating {
    item: (u16, i16),
    count: Option<i32>,
}

pub struct Particles {
    pub system: ParticleSystem,
    pub own_potion: OwnPotion,
    tiles: Option<BlockTiles>,
    items: Arc<ItemIcons>,
    critical_hits: Vec<CriticalHit>,
    own_hits: [OwnHit; OWN_HIT_SLOTS],
    pub hit_style: HitParticles,
    own_wet: Option<bool>,
    wet: HashMap<i32, bool>,
    eating: HashMap<i32, Eating>,
    cues: Vec<FireworkCue>,
    delayed: Vec<(u32, FireworkCue)>,
    rng: JavaRandom,
    /// Not shown yet.
    spawns: Vec<Spawn>,
    noises: Vec<Noise>,
    fed: Fed,
}

fn block_tint(world: &World, at: [i32; 3], state: BlockState) -> [f32; 3] {
    let white = [255; 3];
    let slot = match render_tables().state(state).tint[2] {
        tint::NONE => model_state::model_tint(state.id()),
        slot => slot,
    };
    let slot = tint::blended(slot);
    let kind = match slot {
        tint::GRASS => Some(Kind::Grass),
        tint::FOLIAGE => Some(Kind::Foliage),
        _ => None,
    };
    let colour = if state.id() == GRASS_BLOCK || slot == tint::NONE {
        white
    } else if slot == tint::DYNAMIC {
        model_state::dynamic_tint(state).unwrap_or(white)
    } else if let Some((kind, colors)) = kind.zip(biome_colors::installed()) {
        colors.blended(kind, at, |x, z| world.biome_at(x, z))
    } else {
        tint::color(slot)
    };
    colour.map(|channel| f32::from(channel) / 255.0)
}

fn block_texture(
    tiles: Option<&BlockTiles>,
    world: &World,
    at: [i32; 3],
    state: BlockState,
) -> Option<BlockTexture> {
    let rect = tiles?.rect(state)?;
    Some(BlockTexture {
        rect,
        tint: block_tint(world, at, state),
    })
}

fn item_sprite(
    tiles: Option<&BlockTiles>,
    items: &ItemIcons,
    item: u16,
    damage: i16,
) -> Option<Sprite> {
    match items.particle_icon(item, damage)? {
        ParticleIcon::Icon(icon) => Some(Sprite::Item {
            rect: mako_render::item_icon_uv(icon),
        }),
        ParticleIcon::Block => {
            let state = BlockState::new(item, (damage & 15) as u8);
            tiles?.rect(state).map(|rect| Sprite::Block {
                rect,
                tint: [1.0; 3],
            })
        }
    }
}

fn packet_sprite(
    tiles: Option<&BlockTiles>,
    items: &ItemIcons,
    world: &World,
    position: [f32; 3],
    id: i32,
    data: [i32; 2],
) -> Option<Sprite> {
    match id {
        BLOCK_CRACK | BLOCK_DUST => {
            let at = position.map(|v| v.floor() as i32);
            block_texture(tiles, world, at, state_from_data(data[0]))
                .map(|BlockTexture { rect, tint }| Sprite::Block { rect, tint })
        }
        ITEM_CRACK => item_sprite(
            tiles,
            items,
            u16::try_from(data[0]).ok()?,
            i16::try_from(data[1]).ok()?,
        ),
        SNOWBALL => item_sprite(tiles, items, ITEM_SNOWBALL, 0),
        SLIME => item_sprite(tiles, items, ITEM_SLIME_BALL, 0),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct CriticalHit {
    entity: i32,
    magic: bool,
    remaining: u8,
    waves: u8,
    size: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct OwnHit {
    entity: i32,
    kinds: u8,
    ticks: u8,
}

impl CriticalHit {
    fn emit(self, system: &mut ParticleSystem, world: &World) -> bool {
        let Some(entity) = world.entities.get(self.entity) else {
            return false;
        };
        let (width, height) = entity_dimensions(entity.kind);
        let (x, y, z) = entity.pos.to_blocks();
        for _ in 0..self.waves {
            mako_particles::critical_wave(
                system,
                world,
                [x, y + f64::from(height) / 2.0, z],
                width,
                height,
                self.magic,
                self.size,
            );
        }
        true
    }
}

fn entity_dimensions(kind: EntityKind) -> (f32, f32) {
    let size = match kind {
        EntityKind::Player { .. } => None,
        EntityKind::Mob { kind } => mob_size(kind),
        EntityKind::Object { kind, .. } => object_size(kind),
        EntityKind::Painting { .. } | EntityKind::XpOrb { .. } => return (0.5, 0.5),
    };
    size.map_or((0.6, 1.8), |size| (size.width, size.height))
}

/// Boats, minecarts and armor stands. Whatever else moves is in `projectiles.rs`.
fn floats(kind: EntityKind) -> bool {
    matches!(
        kind,
        EntityKind::Object {
            kind: 1 | 10 | 78,
            ..
        }
    )
}

pub fn state_from_data(data: i32) -> BlockState {
    BlockState::new((data & 0xfff) as u16, ((data >> 12) & 0xf) as u8)
}

impl Particles {
    pub fn new() -> Self {
        Self {
            system: ParticleSystem::new(0x4d41_4b4f),
            own_potion: OwnPotion::default(),
            tiles: None,
            items: Arc::default(),
            critical_hits: Vec::new(),
            own_hits: [OwnHit::default(); OWN_HIT_SLOTS],
            hit_style: HitParticles::default(),
            own_wet: None,
            wet: HashMap::new(),
            eating: HashMap::new(),
            cues: Vec::new(),
            delayed: Vec::new(),
            rng: JavaRandom::new(0x4d41_4b4f),
            spawns: Vec::new(),
            noises: Vec::new(),
            fed: Fed::default(),
        }
    }

    pub fn set_items(&mut self, items: Arc<ItemIcons>) {
        self.items = items;
    }

    fn item_sprite(&self, item: u16, damage: i16) -> Option<Sprite> {
        item_sprite(self.tiles.as_ref(), &self.items, item, damage)
    }

    pub fn item_crack(
        &mut self,
        eye: [f64; 3],
        (yaw, pitch): (f32, f32),
        (item, damage): (u16, i16),
        count: usize,
    ) {
        if let Some(texture) = self.item_sprite(item, damage) {
            mako_particles::item_crack(&mut self.system, eye, yaw, pitch, count, texture);
        }
    }

    pub fn thrown_impact(&mut self, viewer: [f64; 3], object: u8, at: [f64; 3]) {
        if !ParticleSystem::in_range(viewer, at, false) {
            return;
        }
        let texture = if object == OBJECT_EGG {
            self.item_sprite(ITEM_EGG, 0)
        } else {
            self.item_sprite(ITEM_SNOWBALL, 0)
        };
        mako_particles::thrown_impact(&mut self.system, object, at, texture);
    }

    fn swirl(
        &mut self,
        feet: [f64; 3],
        size: (f32, f32),
        colour: i32,
        ambient: bool,
        invisible: bool,
    ) {
        let rng = &mut self.system.rng;
        let mut show = if invisible {
            rng.below(15) == 0
        } else {
            rng.below(2) == 0
        };
        if ambient {
            show &= rng.below(5) == 0;
        }
        if show {
            mako_particles::potion_swirl(&mut self.system, feet, size, colour, ambient);
        }
    }

    fn other_eating(&mut self, world: &World, eye: [f64; 3]) {
        self.eating.retain(|id, _| {
            world
                .entities
                .get(*id)
                .is_some_and(|entity| entity.is_using_item())
        });
        for (&id, entity) in world.entities.iter() {
            if !matches!(entity.kind, EntityKind::Player { .. }) || !entity.is_using_item() {
                continue;
            }
            let held = entity.equipment[SLOT_HELD]
                .as_ref()
                .map(|worn| (worn.item, worn.damage));
            let state = self.eating.entry(id).or_insert(Eating {
                item: held.unwrap_or_default(),
                count: held
                    .filter(|(item, _)| mako_physics::is_food(*item))
                    .map(|_| mako_physics::food_use_ticks()),
            });
            if held != Some(state.item) {
                state.count = None;
            }
            let Some(count) = state.count else {
                continue;
            };
            state.count = Some(count - 1);
            if count > EAT_TICKS || count % EAT_INTERVAL != 0 {
                continue;
            }
            let (x, y, z) = entity.pos.to_blocks();
            if !ParticleSystem::in_range(eye, [x, y, z], false) {
                continue;
            }
            let sneak = if entity.flags & FLAG_SNEAKING != 0 {
                SNEAK_EYE_DROP
            } else {
                0.0
            };
            let item = state.item;
            let damage = if matches!(item.0, 322 | 349 | 350) {
                item.1
            } else {
                0
            };
            self.item_crack(
                [x, y + PLAYER_EYE - sneak, z],
                (entity.yaw_degrees(), entity.pitch_degrees()),
                (item.0, damage),
                EAT_CRACKS,
            );
        }
    }

    pub fn entity_effects(&mut self, world: &World, player: &Player) {
        let own_body = Body {
            pos: [player.x, player.y, player.z],
            motion: [player.motion_x, player.motion_y, player.motion_z],
            width: PLAYER_WIDTH,
            height: PLAYER_HEIGHT,
            ..Body::default()
        };
        if self.own_wet.replace(player.in_water) == Some(false) && player.in_water {
            living::splash(&own_body, &mut self.rng, &mut self.spawns);
        }
        let own = self.own_potion;
        if own.colour > 0 {
            let size = (PLAYER_WIDTH, PLAYER_HEIGHT);
            self.swirl(own_body.pos, size, own.colour, own.ambient, own.invisible);
        }
        self.other_eating(world, [player.x, player.y + PLAYER_EYE, player.z]);
        self.wet.retain(|id, _| world.entities.get(*id).is_some());
        for (&id, entity) in world.entities.iter() {
            let living = matches!(
                entity.kind,
                EntityKind::Player { .. } | EntityKind::Mob { .. }
            );
            let pos = entity.smooth.pos;
            if !(living || floats(entity.kind))
                || !ParticleSystem::in_range(own_body.pos, pos, false)
            {
                self.wet.remove(&id);
                continue;
            }
            let size = hitbox_size(entity);
            let wet = touches_water(world, pos, size);
            if self.wet.insert(id, wet) == Some(false) && wet {
                let body = Body {
                    pos,
                    motion: entity.smooth.motion,
                    width: size.0,
                    height: size.1,
                    ..Body::default()
                };
                living::splash(&body, &mut self.rng, &mut self.spawns);
            }
            let colour = entity.meta_int(META_POTION_COLOUR);
            if !living || colour <= 0 {
                continue;
            }
            let ambient = entity.meta_int(META_POTION_AMBIENT) & 0xff != 0;
            let invisible = entity.flags & FLAG_INVISIBLE != 0;
            self.swirl(pos, size, colour, ambient, invisible);
        }
        self.show_spawns(world, own_body.pos);
    }

    /// What the blocks around the player give off.
    pub fn block_effects(&mut self, world: &World, feet: [f64; 3], rain: f32, barriers: bool) {
        let cell = feet.map(|v| v.floor() as i32);
        let rained_on = |at| rains_on(world, rain, at);
        let (rng, out) = (&mut self.rng, &mut self.spawns);
        mako_particles::display::ambient(
            world,
            cell,
            barriers,
            &rained_on,
            rng,
            out,
            &mut self.noises,
        );
        self.show_spawns(world, feet);
    }

    pub fn spawner_effects(&mut self, at: [i32; 3]) {
        living::spawner_flame(at, &mut self.rng, &mut self.spawns);
    }

    /// What mobs and vehicles give off.
    pub fn mob_effects(&mut self, world: &World, animator: &Animator, viewer: [f64; 3]) {
        let (rng, out) = (&mut self.rng, &mut self.spawns);
        let given = (out, &mut self.noises);
        entity_particles::tick(world, animator, &mut self.fed, viewer, rng, given);
        self.show_spawns(world, viewer);
    }

    pub fn puff(&mut self, at: [f64; 3]) {
        self.spawns
            .push(Spawn::still(mako_particles::spawn::EXPLOSION_LARGE, at));
    }

    /// The sounds of what gave off particles.
    pub fn drain_noises(&mut self) -> std::vec::Drain<'_, Noise> {
        self.noises.drain(..)
    }

    pub fn feed(&mut self, world: &World, id: i32, item: u16) {
        if let Some(animal) = world.entities.get(id) {
            self.fed.feed(id, animal, item);
        }
    }

    pub fn add(&mut self, spawns: impl Iterator<Item = Spawn>) {
        self.spawns.extend(spawns);
    }

    fn show_spawns(&mut self, world: &World, viewer: [f64; 3]) {
        let mut spawns = std::mem::take(&mut self.spawns);
        let (tiles, items) = (self.tiles.as_ref(), &self.items);
        self.system.show(viewer, &spawns, |one| {
            let block = one.block.map_or(0, |state| {
                i32::from(state.id()) | i32::from(state.meta()) << 12
            });
            let at = one.pos.map(|v| v as f32);
            packet_sprite(tiles, items, world, at, one.id, [block, 0])
        });
        spawns.clear();
        self.spawns = spawns;
    }

    fn show_shards(&mut self, viewer: [f64; 3], pos: [f64; 3], item: u16, damage: i16) {
        let mut shards = Vec::new();
        world_events::shards(pos, &mut self.rng, &mut shards);
        let sprite = self.item_sprite(item, damage);
        self.system.show(viewer, &shards, |_| sprite);
    }

    fn world_effect(&mut self, world: &World, viewer: [f64; 3], id: i32, at: [i32; 3], data: i32) {
        let corner = at.map(f64::from);
        let (rng, out) = (&mut self.rng, &mut self.spawns);
        match id {
            2000 => world_events::dispenser_smoke(at, data, rng, out),
            2001 => {
                let texture = self.block_texture(world, at, state_from_data(data));
                mako_particles::break_block(&mut self.system, at, texture);
            }
            2002 => {
                let damage = data as i16;
                self.show_shards(viewer, corner, ITEM_POTION, damage);
                let [_, r, g, b] = potion_color(damage).to_be_bytes();
                let colour = [r, g, b].map(|c| f32::from(c) / 255.0);
                let instant = matches!(damage & 15, 5 | 12);
                let swirls = world_events::potion_swirls(at, instant, &mut self.rng);
                self.system.potion_cloud(viewer, &swirls, colour);
            }
            2003 => {
                world_events::eye_ring(at, out);
                let [x, y, z] = corner;
                self.show_shards(viewer, [x + 0.5, y, z + 0.5], ITEM_EYE_OF_ENDER, 0);
            }
            2004 => world_events::spawner_burst(at, rng, out),
            2005 => {
                if let Some(shape) = mako_physics::outline_box(world, at, &mut Vec::new()) {
                    let tall = shape.max_y - corner[1];
                    world_events::growth(at, data, tall, rng, out);
                }
            }
            _ => {}
        }
        self.show_spawns(world, viewer);
    }

    pub fn set_tiles(&mut self, tiles: BlockTiles) {
        self.tiles = Some(tiles);
    }

    pub fn block_rect(&self, state: mako_world::BlockState) -> Option<[f32; 4]> {
        self.tiles.as_ref()?.rect(state)
    }

    pub fn set_option(&mut self, option: u8) {
        self.system.setting = Setting::from_option(option);
    }

    pub fn clear(&mut self) {
        self.system.clear();
        self.critical_hits.clear();
        self.own_hits = [OwnHit::default(); OWN_HIT_SLOTS];
        self.own_wet = None;
        self.wet.clear();
        self.eating.clear();
        self.own_potion = OwnPotion::default();
        self.cues.clear();
        self.delayed.clear();
        self.spawns.clear();
        self.noises.clear();
        self.fed.clear();
    }

    pub fn drain_cues(&mut self) -> std::vec::Drain<'_, FireworkCue> {
        self.cues.drain(..)
    }

    pub fn rocket_trail(&mut self, viewer: [f64; 3], at: [f64; 3], motion: [f64; 3]) {
        if ParticleSystem::in_range(viewer, at, false) {
            mako_particles::firework::rocket_trail(&mut self.system, at, motion);
        }
    }

    fn firework(&mut self, at: [f64; 3], tag: Option<&[u8]>, eye: [f64; 3]) {
        if !ParticleSystem::in_range(eye, at, true) {
            return;
        }
        let explosions = tag.map(firework::explosions).unwrap_or_default();
        if explosions.is_empty() {
            return;
        }
        firework::burst(&mut self.system, at, &explosions);
        let far = (0..3).map(|i| (eye[i] - at[i]).powi(2)).sum::<f64>() >= FIREWORK_FAR_SQUARED;
        let name = match (firework::has_large_ball(&explosions), far) {
            (false, false) => "fireworks.blast",
            (false, true) => "fireworks.blast_far",
            (true, false) => "fireworks.largeBlast",
            (true, true) => "fireworks.largeBlast_far",
        };
        let pitch = 0.95 + self.system.rng.unit() as f32 * 0.1;
        self.cues.push(FireworkCue {
            name,
            at,
            volume: FIREWORK_VOLUME,
            pitch,
        });
        if let Some(delay) = firework::twinkle_delay(&explosions) {
            let cue = FireworkCue {
                name: if far {
                    "fireworks.twinkle_far"
                } else {
                    "fireworks.twinkle"
                },
                at,
                volume: FIREWORK_VOLUME,
                pitch: 0.95 + self.system.rng.unit() as f32 * 0.1,
            };
            self.delayed.push((delay, cue));
        }
    }

    pub fn tick(&mut self, world: &World) {
        let mut i = 0;
        while i < self.delayed.len() {
            self.delayed[i].0 -= 1;
            if self.delayed[i].0 == 0 {
                let (_, cue) = self.delayed.swap_remove(i);
                self.cues.push(cue);
            } else {
                i += 1;
            }
        }
        self.system.tick(world);
        self.critical_hits.retain_mut(|hit| {
            hit.remaining -= 1;
            hit.emit(&mut self.system, world) && hit.remaining > 0
        });
        for hit in &mut self.own_hits {
            hit.ticks = hit.ticks.saturating_sub(1);
        }
    }

    fn critical(&mut self, world: &World, entity: i32, magic: bool) {
        let hit = CriticalHit {
            entity,
            magic,
            remaining: 1,
            waves: self.hit_style.waves(magic),
            size: self.hit_style.size,
        };
        if hit.emit(&mut self.system, world)
            && hit.emit(&mut self.system, world)
            && self.critical_hits.len() < CRITICAL_EMITTER_CAP
        {
            self.critical_hits.push(hit);
        }
    }

    pub fn attack(&mut self, world: &World, player: &Player, target: i32) {
        let Some(entity) = world.entities.get(target) else {
            return;
        };
        let mut kinds = 0;
        let kind = match entity.kind {
            EntityKind::Player { .. } => None,
            EntityKind::Mob { kind } if self.hit_style.always_show => Some(kind),
            EntityKind::Mob { .. } => return,
            EntityKind::Object { .. } | EntityKind::Painting { .. } | EntityKind::XpOrb { .. } => {
                return;
            }
        };
        if player.fall_distance > 0.0
            && !player.on_ground
            && !player.is_on_ladder(world)
            && !player.in_water
            && world.effects.get(BLINDNESS).is_none()
        {
            self.critical(world, target, false);
            kinds |= PLAIN_CRIT;
        }
        if world.inventory.held().is_some_and(|stack| {
            stack.enchantment_level(SHARPNESS) > 0
                || (matches!(kind, Some(51 | 54 | 57 | 64)) && stack.enchantment_level(SMITE) > 0)
                || (matches!(kind, Some(52 | 59 | 60 | 67))
                    && stack.enchantment_level(BANE_OF_ARTHROPODS) > 0)
        }) {
            self.critical(world, target, true);
            kinds |= MAGIC_CRIT;
        }
        if kinds != 0 {
            self.remember_own_hit(target, kinds);
        }
    }

    fn remember_own_hit(&mut self, entity: i32, kinds: u8) {
        let slot = self
            .own_hits
            .iter()
            .position(|hit| hit.ticks > 0 && hit.entity == entity)
            .unwrap_or_else(|| {
                self.own_hits
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, hit)| hit.ticks)
                    .map_or(0, |(index, _)| index)
            });
        let hit = &mut self.own_hits[slot];
        if hit.ticks == 0 || hit.entity != entity {
            hit.kinds = 0;
        }
        *hit = OwnHit {
            entity,
            kinds: hit.kinds | kinds,
            ticks: OWN_HIT_TICKS,
        };
    }

    fn echo_of_own_hit(&mut self, entity: i32, kind: u8) -> bool {
        if !self.hit_style.always_show {
            return false;
        }
        let Some(hit) = self
            .own_hits
            .iter_mut()
            .find(|hit| hit.ticks > 0 && hit.entity == entity && hit.kinds & kind != 0)
        else {
            return false;
        };
        hit.kinds &= !kind;
        true
    }

    fn server_critical(&mut self, world: &World, entity: i32, magic: bool) {
        let kind = if magic { MAGIC_CRIT } else { PLAIN_CRIT };
        if !self.echo_of_own_hit(entity, kind) {
            self.critical(world, entity, magic);
        }
    }

    pub fn texture(&self, state: BlockState) -> Option<[f32; 4]> {
        self.tiles.as_ref()?.rect(state)
    }

    fn block_texture(
        &self,
        world: &World,
        at: [i32; 3],
        state: BlockState,
    ) -> Option<BlockTexture> {
        block_texture(self.tiles.as_ref(), world, at, state)
    }

    pub fn broke(&mut self, world: &World, block: [i32; 3], state: BlockState) {
        let texture = self.block_texture(world, block, state);
        mako_particles::break_block(&mut self.system, block, texture);
    }

    pub fn hit(&mut self, world: &World, block: [i32; 3], state: BlockState, face: u8) {
        let texture = self.block_texture(world, block, state);
        mako_particles::hit_block(&mut self.system, block, face, texture);
    }

    pub fn sprint(&mut self, world: &World, feet: [f64; 3], motion: [f64; 3], below: BlockState) {
        let at = [
            feet[0].floor() as i32,
            (feet[1] - 0.2).floor() as i32,
            feet[2].floor() as i32,
        ];
        let texture = self.block_texture(world, at, below);
        mako_particles::sprint_dust(&mut self.system, feet, motion, texture);
    }

    pub fn apply(&mut self, events: &[ParticleEvent], eye: [f64; 3], world: &World) {
        for event in events {
            match event {
                ParticleEvent::Packet(packet) => {
                    let tiles = self.tiles.as_ref();
                    let items = &self.items;
                    mako_particles::from_packet(&mut self.system, packet, eye, |id, data| {
                        packet_sprite(tiles, items, world, packet.position, id, data)
                    });
                }
                ParticleEvent::World { id, position, data } => {
                    self.world_effect(world, eye, *id, *position, *data);
                }
                ParticleEvent::Explosion {
                    center,
                    radius,
                    blocks,
                } => {
                    let centre = center.map(f64::from);
                    let (rng, out) = (&mut self.rng, &mut self.spawns);
                    world_events::explosion(centre, *radius, blocks, rng, out);
                    self.show_spawns(world, eye);
                }
                ParticleEvent::Status { entity, status } => {
                    if let Some(entity) = world.entities.get(*entity) {
                        let (x, y, z) = entity.pos.to_blocks();
                        let size = match entity.kind {
                            EntityKind::Mob { kind } => mob_size(kind),
                            _ => None,
                        };
                        let body = size.map_or((0.6, 1.8), |size| {
                            (f64::from(size.width), f64::from(size.height))
                        });
                        mako_particles::entity_status(&mut self.system, *status, [x, y, z], body);
                    }
                }
                ParticleEvent::Note { position, note } => {
                    mako_particles::note(&mut self.system, *position, *note);
                }
                ParticleEvent::Firework { at, tag, .. } => self.firework(*at, tag.as_deref(), eye),
                ParticleEvent::Animation { entity, kind } => match *kind {
                    ANIMATION_CRITICAL => self.server_critical(world, *entity, false),
                    ANIMATION_MAGIC_CRITICAL => self.server_critical(world, *entity, true),
                    _ => {}
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    fn rocket_tag(explosions: Vec<mako_protocol::nbt::Nbt>) -> Arc<[u8]> {
        use mako_protocol::nbt::Nbt;
        let root = Nbt::Compound(vec![(
            "Fireworks".to_owned(),
            Nbt::Compound(vec![("Explosions".to_owned(), Nbt::List(explosions))]),
        )]);
        let mut raw = Vec::new();
        mako_protocol::nbt::write_root(&mut raw, Some(&root));
        Arc::from(raw)
    }

    fn explosion(kind: i8, flicker: i8) -> mako_protocol::nbt::Nbt {
        use mako_protocol::nbt::Nbt;
        Nbt::Compound(vec![
            ("Type".to_owned(), Nbt::Byte(kind)),
            ("Flicker".to_owned(), Nbt::Byte(flicker)),
            ("Colors".to_owned(), Nbt::Ints(vec![0xb3312c])),
        ])
    }

    fn firework_event(tag: Option<Arc<[u8]>>) -> [ParticleEvent; 1] {
        [ParticleEvent::Firework {
            entity: 3,
            at: [0.0, 80.0, 0.0],
            tag,
        }]
    }

    #[test]
    fn a_firework_burst_spawns_its_stars_and_one_blast_sound() {
        let mut particles = Particles::new();
        let world = World::new();
        let tag = rocket_tag(vec![explosion(0, 0)]);
        particles.apply(&firework_event(Some(tag)), [0.0, 70.0, 0.0], &world);
        particles.tick(&world);
        assert_eq!(particles.system.len(), 98);
        let cues: Vec<_> = particles.drain_cues().collect();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].name, "fireworks.blast");
        assert_eq!(cues[0].at, [0.0, 80.0, 0.0]);
        assert!((0.95..1.05).contains(&cues[0].pitch));
    }

    #[test]
    fn only_large_balls_use_the_large_blast_and_distance_picks_the_far_sound() {
        let mut particles = Particles::new();
        let world = World::new();
        let large = rocket_tag(vec![explosion(1, 0)]);
        let star = rocket_tag(vec![explosion(2, 0)]);
        particles.apply(
            &firework_event(Some(large.clone())),
            [0.0, 70.0, 0.0],
            &world,
        );
        particles.apply(&firework_event(Some(large)), [40.0, 70.0, 0.0], &world);
        particles.apply(&firework_event(Some(star)), [0.0, 70.0, 0.0], &world);
        let names: Vec<_> = particles.drain_cues().map(|cue| cue.name).collect();
        assert_eq!(
            names,
            [
                "fireworks.largeBlast",
                "fireworks.largeBlast_far",
                "fireworks.blast"
            ]
        );
    }

    #[test]
    fn a_rocket_without_stars_makes_nothing_and_a_twinkle_follows_sixteen_ticks_later() {
        let mut particles = Particles::new();
        let world = World::new();
        particles.apply(&firework_event(None), [0.0, 70.0, 0.0], &world);
        particles.tick(&world);
        assert!(particles.system.is_empty());
        assert_eq!(particles.drain_cues().count(), 0);
        let tag = rocket_tag(vec![explosion(0, 1)]);
        particles.apply(&firework_event(Some(tag)), [0.0, 70.0, 0.0], &world);
        assert_eq!(particles.drain_cues().count(), 1);
        for _ in 0..15 {
            particles.tick(&world);
        }
        assert_eq!(particles.drain_cues().count(), 0);
        particles.tick(&world);
        let cues: Vec<_> = particles.drain_cues().collect();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].name, "fireworks.twinkle");
    }

    #[test]
    fn bursts_out_of_range_make_nothing() {
        let mut particles = Particles::new();
        particles.apply(&firework_event(None), [0.0, 70.0, 400.0], &World::new());
        assert!(particles.system.is_empty());
        assert_eq!(particles.drain_cues().count(), 0);
    }

    #[test]
    fn a_flying_rocket_drops_sparks_only_near_the_viewer() {
        let mut particles = Particles::new();
        particles.rocket_trail([0.0; 3], [1.0, 2.0, 1.0], [0.0, 0.3, 0.0]);
        particles.rocket_trail([0.0; 3], [100.0, 2.0, 1.0], [0.0, 0.3, 0.0]);
        assert_eq!(particles.system.len(), 1);
    }

    use super::*;
    use mako_particles::Sprite;
    use mako_world::{
        Column, ColumnPos, Enchantment, FixedPos, ItemStack, inventory::HOTBAR_START,
    };
    use serde_json::Value;

    fn tile(name: &str) -> [f32; 4] {
        let rect = mako_render::checker_atlas().tiles[name];
        [rect.u0, rect.v0, rect.u1, rect.v1]
    }

    fn broken_texture(state: BlockState) -> BlockTexture {
        let mut particles = Particles::new();
        particles.set_tiles(BlockTiles::new(&mako_render::checker_atlas()));
        particles
            .block_texture(&World::new(), [0, 64, 0], state)
            .unwrap()
    }

    #[test]
    fn break_particles_use_the_particle_texture_of_each_block() {
        for (id, meta, name) in [
            (1, 0, "stone"),
            (2, 0, "dirt"),
            (3, 0, "dirt"),
            (12, 0, "sand"),
            (12, 1, "red_sand"),
            (17, 0, "log_oak"),
            (17, 1, "log_spruce"),
            (17, 4, "log_oak"),
            (18, 0, "leaves_oak"),
            (20, 0, "glass"),
            (16, 0, "coal_ore"),
            (56, 0, "diamond_ore"),
            (35, 14, "wool_colored_red"),
            (5, 2, "planks_birch"),
        ] {
            let texture = broken_texture(BlockState::new(id, meta));
            assert_eq!(texture.rect, tile(name), "{id}:{meta} {name}");
        }
    }

    #[test]
    fn crafting_tables_furnaces_and_mushroom_blocks_use_their_vanilla_particle() {
        assert_eq!(
            broken_texture(BlockState::new(58, 0)).rect,
            tile("crafting_table_front")
        );
        for facing in 2..=5 {
            assert_eq!(
                broken_texture(BlockState::new(61, facing)).rect,
                tile("furnace_front_off")
            );
            assert_eq!(
                broken_texture(BlockState::new(62, facing)).rect,
                tile("furnace_front_on")
            );
        }
        assert_eq!(
            broken_texture(BlockState::new(99, 14)).rect,
            tile("mushroom_block_inside")
        );
    }

    #[test]
    fn different_blocks_never_share_one_particle_texture() {
        let rects: Vec<_> = [1, 2, 12, 17, 18, 20, 16]
            .into_iter()
            .map(|id| broken_texture(BlockState::new(id, 0)).rect)
            .collect();
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn untinted_blocks_and_grass_blocks_keep_the_plain_tint() {
        for (id, meta) in [(1, 0), (2, 0), (3, 0), (12, 0), (17, 0), (20, 0), (16, 0)] {
            assert_eq!(
                broken_texture(BlockState::new(id, meta)).tint,
                [1.0; 3],
                "{id}"
            );
        }
    }

    #[test]
    fn leaves_and_tall_grass_take_the_biome_tint() {
        let colour = |channels: [u8; 3]| channels.map(|c| f32::from(c) / 255.0);
        assert_eq!(
            broken_texture(BlockState::new(18, 1)).tint,
            colour(tint::color(tint::SPRUCE))
        );
        assert_eq!(
            broken_texture(BlockState::new(18, 2)).tint,
            colour(tint::color(tint::BIRCH))
        );
        assert_eq!(
            broken_texture(BlockState::new(18, 0)).tint,
            colour(tint::color(tint::FOLIAGE))
        );
        assert_eq!(
            broken_texture(BlockState::new(31, 1)).tint,
            colour(tint::color(tint::GRASS))
        );
        assert_eq!(broken_texture(BlockState::new(31, 0)).tint, [1.0; 3]);
    }

    #[test]
    fn world_effect_and_packet_particles_carry_the_block_texture() {
        let mut particles = Particles::new();
        particles.set_tiles(BlockTiles::new(&mako_render::checker_atlas()));
        let world = World::new();
        let data = 12 | (1 << 12);
        particles.apply(
            &[ParticleEvent::World {
                id: 2001,
                position: [3, 70, 3],
                data,
            }],
            [3.0, 70.0, 3.0],
            &world,
        );
        assert_eq!(particles.system.len(), 64);
        let expected = tile("red_sand");
        for p in particles.system.particles() {
            let Sprite::Block { rect, .. } = p.sprite else {
                panic!("not a block sprite")
            };
            assert!(rect[0] >= expected[0] && rect[2] <= expected[2] + 1e-6);
            assert!(rect[1] >= expected[1] && rect[3] <= expected[3] + 1e-6);
        }
    }

    #[test]
    fn block_data_splits_id_and_meta() {
        let state = state_from_data(35 | (14 << 12));
        assert_eq!((state.id(), state.meta()), (35, 14));
    }

    #[test]
    fn crit_event_without_the_entity_spawns_nothing() {
        let mut particles = Particles::new();
        let world = World::new();
        particles.apply(
            &[ParticleEvent::Animation { entity: 7, kind: 4 }],
            [0.0; 3],
            &world,
        );
        assert!(particles.system.is_empty());
    }

    fn target_world(enchanted: bool) -> World {
        let mut world = World::new();
        world.entities.spawn(
            90000,
            mako_world::Entity::new(
                EntityKind::Player { uuid: 0 },
                FixedPos {
                    x: 16,
                    y: 128,
                    z: 96,
                },
                0,
                0,
            ),
        );
        if enchanted {
            let mut sword = ItemStack::new(276, 1, 0);
            sword.enchantments.push(Enchantment {
                id: SHARPNESS,
                level: 1,
            });
            world.inventory.set_slot(HOTBAR_START, Some(sword));
        }
        world
    }

    fn falling_player() -> Player {
        let mut player = Player::new(0.5, 4.0, 0.5, 0.0, 0.0);
        player.on_ground = false;
        player.fall_distance = 2.0;
        player
    }

    fn sparks(particles: &Particles, cell: [i32; 2]) -> usize {
        particles
            .system
            .particles()
            .iter()
            .filter(|p| p.sprite == Sprite::Sheet { cell })
            .count()
    }

    fn crit_style(crits: u8, sharpness: u8, always_show: bool, size: f32) -> HitParticles {
        HitParticles {
            crits,
            sharpness,
            always_show,
            size,
        }
    }

    #[test]
    fn multipliers_repeat_each_wave_and_size_scales_the_sparks() {
        let world = target_world(true);
        let player = falling_player();
        let mut plain = Particles::new();
        let mut boosted = Particles::new();
        boosted.hit_style = crit_style(3, 5, false, 1.5);
        plain.attack(&world, &player, 90000);
        boosted.attack(&world, &player, 90000);
        let (crit, magic) = ([1, 4], [2, 4]);
        assert!(sparks(&plain, crit) > 0 && sparks(&plain, magic) > 0);
        assert!(sparks(&boosted, crit) > sparks(&plain, crit));
        assert!(sparks(&boosted, magic) > sparks(&plain, magic));
        assert!(sparks(&boosted, crit) <= 3 * 16);
        assert!(sparks(&boosted, magic) <= 5 * 16);
        let mut bigger = Particles::new();
        bigger.hit_style = crit_style(1, 1, false, 1.5);
        bigger.attack(&world, &player, 90000);
        assert_eq!(bigger.system.len(), plain.system.len());
        for (a, b) in plain
            .system
            .particles()
            .iter()
            .zip(bigger.system.particles())
        {
            assert_eq!(b.scale, a.scale * 1.5);
        }
    }

    #[test]
    fn hits_without_vanilla_crit_conditions_show_no_crits() {
        let world = target_world(false);
        let mut player = Player::new(0.5, 4.0, 0.5, 0.0, 0.0);
        player.on_ground = true;
        let mut particles = Particles::new();
        particles.hit_style = crit_style(5, 5, true, 2.0);
        particles.attack(&world, &player, 90000);
        assert!(particles.system.is_empty());
    }

    #[test]
    fn always_show_draws_own_crits_once_and_skips_the_server_echo() {
        let world = target_world(false);
        let player = falling_player();
        let echo = [ParticleEvent::Animation {
            entity: 90000,
            kind: ANIMATION_CRITICAL,
        }];
        let mut vanilla = Particles::new();
        vanilla.attack(&world, &player, 90000);
        let local = vanilla.system.len();
        vanilla.apply(&echo, [0.0; 3], &world);
        assert!(vanilla.system.len() > local);

        let mut once = Particles::new();
        once.hit_style = crit_style(1, 1, true, 1.0);
        once.attack(&world, &player, 90000);
        let local = once.system.len();
        assert!(local > 0);
        once.apply(&echo, [0.0; 3], &world);
        assert_eq!(once.system.len(), local);
        once.apply(&echo, [0.0; 3], &world);
        assert!(once.system.len() > local);
    }

    #[test]
    fn server_crits_on_other_targets_and_after_the_window_still_show() {
        let world = target_world(false);
        let player = falling_player();
        let mut particles = Particles::new();
        particles.hit_style = crit_style(1, 1, true, 1.0);
        particles.attack(&world, &player, 90000);
        for _ in 0..OWN_HIT_TICKS {
            particles.tick(&world);
        }
        particles.system.clear();
        particles.apply(
            &[ParticleEvent::Animation {
                entity: 90000,
                kind: ANIMATION_CRITICAL,
            }],
            [0.0; 3],
            &world,
        );
        assert!(!particles.system.is_empty());
        particles.attack(&world, &player, 90000);
        assert!(!particles.echo_of_own_hit(90000, MAGIC_CRIT));
        assert!(particles.echo_of_own_hit(90000, PLAIN_CRIT));
        assert!(!particles.echo_of_own_hit(7, PLAIN_CRIT));
    }

    #[derive(Clone, Copy)]
    struct Geometry {
        centre: [f64; 3],
        spread: [f64; 3],
        width: f32,
        height: f32,
    }

    const PLAYER_GEOMETRY: Geometry = Geometry {
        centre: [0.5, 4.9, 3.0],
        spread: [0.15, 0.45, 0.15],
        width: 0.6,
        height: 1.8,
    };

    fn geometry_of(trace: &Value) -> anyhow::Result<Geometry> {
        let target = trace["ticks"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|tick| tick["entities"].get(0))
            .ok_or_else(|| anyhow::anyhow!("no target box"))?;
        let b: Vec<f64> = target["box"]
            .as_array()
            .into_iter()
            .flatten()
            .map(hex_f64)
            .collect();
        anyhow::ensure!(b.len() == 6, "box needs six values");
        let (width, height) = ((b[3] - b[0]) as f32, (b[4] - b[1]) as f32);
        Ok(Geometry {
            centre: [
                (b[0] + b[3]) / 2.0,
                b[1] + f64::from(height) / 2.0,
                (b[2] + b[5]) / 2.0,
            ],
            spread: [
                f64::from(width) / 4.0,
                f64::from(height) / 4.0,
                f64::from(width) / 4.0,
            ],
            width,
            height,
        })
    }

    fn hex_f64(value: &Value) -> f64 {
        f64::from_bits(
            u64::from_str_radix(value.as_str().unwrap_or_default(), 16).unwrap_or_default(),
        )
    }

    fn hex_f32(value: &Value) -> f32 {
        f32::from_bits(
            u32::from_str_radix(value.as_str().unwrap_or_default(), 16).unwrap_or_default(),
        )
    }

    struct Recorded {
        d: [f64; 3],
        off: [f64; 3],
        kind: usize,
        grounded: bool,
    }

    fn recorded_spark(spark: &Value, geometry: Geometry) -> Recorded {
        let vel = [
            hex_f64(&spark["vx"]),
            hex_f64(&spark["vy"]),
            hex_f64(&spark["vz"]),
        ];
        assert_eq!(spark["age"], 1);
        assert!((4..=9).contains(&spark["maxAge"].as_i64().unwrap_or_default()));
        let scale = hex_f32(&spark["scale"]);
        assert!((0.74..=1.51).contains(&scale));
        assert_eq!(hex_f32(&spark["alpha"]), 1.0);
        assert_eq!(hex_f32(&spark["gravityStrength"]), 0.0);
        let grounded = spark["on_ground"].as_bool().unwrap_or(true);
        assert!(!spark["no_clip"].as_bool().unwrap_or(true));
        let box_: Vec<f64> = spark["box"]
            .as_array()
            .into_iter()
            .flatten()
            .map(hex_f64)
            .collect();
        let pos = [
            hex_f64(&spark["x"]),
            hex_f64(&spark["y"]),
            hex_f64(&spark["z"]),
        ];
        for (axis, half) in [(0, f64::from(0.1f32)), (1, 0.0), (2, f64::from(0.1f32))] {
            assert!((box_[axis] - (pos[axis] - half)).abs() < 1e-12);
            assert!(
                (box_[axis + 3] - (pos[axis] + half + if axis == 1 { 0.2f32.into() } else { 0.0 }))
                    .abs()
                    < 1e-12
            );
        }
        let (red, green, blue) = (
            hex_f32(&spark["red"]),
            hex_f32(&spark["green"]),
            hex_f32(&spark["blue"]),
        );
        let (kind, expect) = match spark["field_5935"].as_u64() {
            Some(1) => (0, (0.96, 0.9)),
            Some(2) => (1, (2.56, 3.0)),
            cell => panic!("unknown oracle hit particle cell {cell:?}"),
        };
        assert_eq!(spark["field_5936"], 4);
        assert!((red * expect.0 as f32 - green).abs() < 0.01);
        assert!((red * expect.1 as f32 - blue).abs() < 0.01);
        assert!(if kind == 0 { red > 0.55 } else { red < 0.3 });
        let vel0 = [vel[0] / 0.7, (vel[1] + 0.02) / 0.7, vel[2] / 0.7];
        let d = [vel0[0] / 0.4, (vel0[1] - 0.09) / 0.4, vel0[2] / 0.4];
        let off = [
            pos[0] - vel0[0] - geometry.centre[0],
            pos[1] - vel0[1] - geometry.centre[1],
            pos[2] - vel0[2] - geometry.centre[2],
        ];
        if grounded {
            let feet = geometry.centre[1] - f64::from(geometry.height) / 2.0;
            assert!((pos[1] - feet).abs() < 1e-9, "grounded spark off the floor");
        }
        Recorded {
            d,
            off,
            kind,
            grounded,
        }
    }

    fn check_spread(geometry: Geometry, d: [f64; 3], off: [f64; 3], norms: &mut Vec<f64>) {
        for (axis, base) in [(0, 0.01), (1, 0.03), (2, 0.01)] {
            let tolerance = f64::max(base, 0.05 * geometry.spread[axis]);
            assert!(
                (off[axis] - d[axis] * geometry.spread[axis]).abs() < tolerance,
                "axis {axis}: offset {} vs d {}",
                off[axis],
                d[axis]
            );
        }
        let norm = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        assert!(norm <= 1.12, "recovered sphere vector norm {norm}");
        norms.push(norm);
    }

    fn own_sparks(particles: &Particles, geometry: Geometry) -> Vec<Recorded> {
        particles
            .system
            .particles()
            .iter()
            .filter(|spark| spark.age == 1)
            .map(|spark| {
                assert!((4..=9).contains(&spark.max_age));
                assert!((0.74..=1.51).contains(&spark.scale));
                let vel0 = [
                    spark.vel[0] / 0.7,
                    (spark.vel[1] + 0.02) / 0.7,
                    spark.vel[2] / 0.7,
                ];
                let d = [vel0[0] / 0.4, (vel0[1] - 0.09) / 0.4, vel0[2] / 0.4];
                let off = [
                    spark.pos[0] - vel0[0] - geometry.centre[0],
                    spark.pos[1] - vel0[1] - geometry.centre[1],
                    spark.pos[2] - vel0[2] - geometry.centre[2],
                ];
                let (kind, expect) = match spark.sprite {
                    Sprite::Sheet { cell: [1, 4] } => (0, (0.96, 0.9)),
                    Sprite::Sheet { cell: [2, 4] } => (1, (2.56, 3.0)),
                    sprite => panic!("unexpected hit particle sprite {sprite:?}"),
                };
                let [red, green, blue] = spark.colour;
                assert!((red * expect.0 as f32 - green).abs() < 0.01);
                assert!((red * expect.1 as f32 - blue).abs() < 0.01);
                assert!(if kind == 0 { red > 0.55 } else { red < 0.3 });
                Recorded {
                    d,
                    off,
                    kind,
                    grounded: false,
                }
            })
            .collect()
    }

    #[test]
    fn hit_particles_match_the_vanilla_recording() -> anyhow::Result<()> {
        for (trace, from_packet, enchanted) in [
            (
                include_str!("../tests/fixtures/critical_animation.json"),
                true,
                false,
            ),
            (
                include_str!("../tests/fixtures/critical_plain.json"),
                false,
                false,
            ),
            (
                include_str!("../tests/fixtures/critical_enchanted.json"),
                false,
                true,
            ),
        ] {
            let trace: Value = serde_json::from_str(trace)?;
            let mut world = World::new();
            let position = FixedPos {
                x: 16,
                y: 128,
                z: 96,
            };
            world.entities.spawn(
                90000,
                mako_world::Entity::new(EntityKind::Player { uuid: 0 }, position, 0, 0),
            );
            if enchanted {
                let mut sword = ItemStack::new(276, 1, 0);
                sword.enchantments.push(Enchantment {
                    id: SHARPNESS,
                    level: 1,
                });
                world.inventory.set_slot(HOTBAR_START, Some(sword));
            }
            let mut player = Player::new(0.5, 4.0, 0.5, 0.0, 0.0);
            let ticks = trace["ticks"]
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("missing ticks"))?;
            let mut particles = Particles::new();
            for start in [1, 7] {
                particles.clear();
                if from_packet {
                    particles.apply(
                        &[ParticleEvent::Animation {
                            entity: 90000,
                            kind: if start == 1 {
                                ANIMATION_CRITICAL
                            } else {
                                ANIMATION_MAGIC_CRITICAL
                            },
                        }],
                        [0.0; 3],
                        &world,
                    );
                } else {
                    player.on_ground = start == 1;
                    player.fall_distance = if player.on_ground { 0.0 } else { 2.0 };
                    particles.attack(&world, &player, 90000);
                }
                let mut waves = Vec::new();
                let mut norms = Vec::new();
                let mut born = [0; 2];
                for tick in 0..3 {
                    if tick > 0 {
                        particles.tick(&world);
                    }
                    let sparks = own_sparks(&particles, PLAYER_GEOMETRY);
                    waves.push(sparks.len());
                    for spark in sparks {
                        check_spread(PLAYER_GEOMETRY, spark.d, spark.off, &mut norms);
                        born[spark.kind] += 1;
                    }
                }
                let emitters = if from_packet {
                    1
                } else if start == 1 {
                    usize::from(enchanted)
                } else {
                    1 + usize::from(enchanted)
                };
                let mut vanilla = [Vec::new(), Vec::new()];
                let mut vanilla_waves = [0; 2];
                for tick in ticks {
                    if tick["tick"].as_i64() != Some(start)
                        && tick["tick"].as_i64() != Some(start + 1)
                    {
                        continue;
                    }
                    let wave = usize::from(tick["tick"].as_i64() == Some(start + 1));
                    for spark in tick["hit_particles"].as_array().into_iter().flatten() {
                        let spark = recorded_spark(spark, PLAYER_GEOMETRY);
                        assert!(!spark.grounded);
                        vanilla[spark.kind].push((spark.d, spark.off));
                        vanilla_waves[wave] += 1;
                    }
                }
                if emitters == 0 {
                    assert!(waves.iter().all(|n| *n == 0));
                    assert!(vanilla_waves.iter().all(|n| *n == 0));
                } else {
                    assert_eq!(waves[2], 0);
                    assert!((emitters * 2..=emitters * 32).contains(&waves[0]));
                    assert!((emitters..=emitters * 16).contains(&waves[1]));
                    assert!((emitters * 2..=emitters * 32).contains(&vanilla_waves[0]));
                    assert!((emitters..=emitters * 16).contains(&vanilla_waves[1]));
                }
                let mean = |norms: &[f64]| norms.iter().sum::<f64>() / norms.len().max(1) as f64;
                assert!(norms.is_empty() || (0.55..=0.95).contains(&mean(&norms)));
                let mut vanilla_norms = Vec::new();
                for sparks in &vanilla {
                    for (d, off) in sparks {
                        check_spread(PLAYER_GEOMETRY, *d, *off, &mut vanilla_norms);
                    }
                }
                assert!(vanilla_norms.is_empty() || (0.55..=0.95).contains(&mean(&vanilla_norms)));
                assert_eq!(born.map(|count| count > 0), vanilla.map(|k| !k.is_empty()));
            }
        }
        Ok(())
    }

    fn target_of(kind: EntityKind) -> World {
        let mut world = World::new();
        world.entities.spawn(
            90000,
            mako_world::Entity::new(
                kind,
                FixedPos {
                    x: 16,
                    y: 128,
                    z: 96,
                },
                0,
                0,
            ),
        );
        world
    }

    fn holding(world: &mut World, enchantment: Option<i16>) {
        if let Some(id) = enchantment {
            let mut sword = ItemStack::new(276, 1, 0);
            sword.enchantments.push(Enchantment { id, level: 1 });
            world.inventory.set_slot(HOTBAR_START, Some(sword));
        }
    }

    fn recorded_births(
        trace: &Value,
        start: i64,
        geometry: Geometry,
    ) -> ([usize; 2], [usize; 2], Vec<f64>) {
        let mut births = [0; 2];
        let mut waves = [0; 2];
        let mut norms = Vec::new();
        for tick in trace["ticks"].as_array().into_iter().flatten() {
            let Some(wave) = tick["tick"]
                .as_i64()
                .and_then(|at| usize::try_from(at - start).ok())
                .filter(|wave| *wave < 2)
            else {
                continue;
            };
            for spark in tick["hit_particles"].as_array().into_iter().flatten() {
                let spark = recorded_spark(spark, geometry);
                if !spark.grounded {
                    check_spread(geometry, spark.d, spark.off, &mut norms);
                }
                births[spark.kind] += 1;
                waves[wave] += 1;
            }
        }
        (births, waves, norms)
    }

    fn our_births(
        particles: &mut Particles,
        world: &World,
        geometry: Geometry,
    ) -> ([usize; 2], [usize; 3], Vec<f64>) {
        let mut births = [0; 2];
        let mut waves = [0; 3];
        let mut norms = Vec::new();
        for (tick, wave) in waves.iter_mut().enumerate() {
            if tick > 0 {
                particles.tick(world);
            }
            let sparks = own_sparks(particles, geometry);
            *wave = sparks.len();
            for spark in sparks {
                check_spread(geometry, spark.d, spark.off, &mut norms);
                births[spark.kind] += 1;
            }
        }
        (births, waves, norms)
    }

    fn same_sprites(ours: [usize; 2], vanilla: [usize; 2]) -> bool {
        ours.map(|count| count > 0) == vanilla.map(|count| count > 0)
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Around {
        Air,
        Water,
        Ladder,
    }

    #[test]
    fn hit_particles_on_every_target_match_the_vanilla_recordings() -> anyhow::Result<()> {
        const PLAYER: EntityKind = EntityKind::Player { uuid: 0 };
        let mob = |kind| EntityKind::Mob { kind };
        let cases = [
            (
                include_str!("../tests/fixtures/critical_plain_zombie.json"),
                mob(54),
                None,
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_plain_pig.json"),
                mob(90),
                None,
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_sharpness_zombie.json"),
                mob(54),
                Some(SHARPNESS),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_sharpness_spider.json"),
                mob(52),
                Some(SHARPNESS),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_smite_zombie.json"),
                mob(54),
                Some(SMITE),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_smite_skeleton.json"),
                mob(51),
                Some(SMITE),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_smite_pigzombie.json"),
                mob(57),
                Some(SMITE),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_smite_spider.json"),
                mob(52),
                Some(SMITE),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_smite_pig.json"),
                mob(90),
                Some(SMITE),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_smite_player.json"),
                PLAYER,
                Some(SMITE),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_bane_zombie.json"),
                mob(54),
                Some(BANE_OF_ARTHROPODS),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_bane_spider.json"),
                mob(52),
                Some(BANE_OF_ARTHROPODS),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_bane_cavespider.json"),
                mob(59),
                Some(BANE_OF_ARTHROPODS),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_bane_silverfish.json"),
                mob(60),
                Some(BANE_OF_ARTHROPODS),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_bane_endermite.json"),
                mob(67),
                Some(BANE_OF_ARTHROPODS),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_blindness_plain.json"),
                PLAYER,
                None,
                true,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_blindness_sharpness.json"),
                mob(54),
                Some(SHARPNESS),
                true,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_ladder_plain.json"),
                mob(54),
                None,
                false,
                Around::Ladder,
            ),
            (
                include_str!("../tests/fixtures/critical_ladder_sharpness.json"),
                mob(54),
                Some(SHARPNESS),
                false,
                Around::Ladder,
            ),
            (
                include_str!("../tests/fixtures/critical_water_plain.json"),
                mob(54),
                None,
                false,
                Around::Water,
            ),
            (
                include_str!("../tests/fixtures/critical_water_sharpness.json"),
                mob(54),
                Some(SHARPNESS),
                false,
                Around::Water,
            ),
            (
                include_str!("../tests/fixtures/critical_bane_player.json"),
                PLAYER,
                Some(BANE_OF_ARTHROPODS),
                false,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_player_blindness_sharpness.json"),
                PLAYER,
                Some(SHARPNESS),
                true,
                Around::Air,
            ),
            (
                include_str!("../tests/fixtures/critical_player_ladder_plain.json"),
                PLAYER,
                None,
                false,
                Around::Ladder,
            ),
            (
                include_str!("../tests/fixtures/critical_player_ladder_sharpness.json"),
                PLAYER,
                Some(SHARPNESS),
                false,
                Around::Ladder,
            ),
            (
                include_str!("../tests/fixtures/critical_player_water_plain.json"),
                PLAYER,
                None,
                false,
                Around::Water,
            ),
            (
                include_str!("../tests/fixtures/critical_player_water_sharpness.json"),
                PLAYER,
                Some(SHARPNESS),
                false,
                Around::Water,
            ),
        ];
        for (trace, kind, enchantment, blind, around) in cases {
            let trace: Value = serde_json::from_str(trace)?;
            let name = trace["scenario"].as_str().unwrap_or_default().to_owned();
            let geometry = geometry_of(&trace)?;
            let (width, height) = entity_dimensions(kind);
            assert_eq!((width, height), (geometry.width, geometry.height), "{name}");
            let mut world = target_of(kind);
            holding(&mut world, enchantment);
            if blind {
                world.effects.apply(mako_world::inventory::Effect {
                    id: BLINDNESS,
                    amplifier: 0,
                    duration: 1000,
                });
            }
            if around == Around::Ladder {
                world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
                world.set_block(0, 4, 0, BlockState::new(65, 2));
            }
            let mut player = Player::new(0.5, 4.0, 0.5, 0.0, 0.0);
            player.in_water = around == Around::Water;
            for start in [1, 7] {
                player.on_ground = start == 1;
                player.fall_distance = if player.on_ground { 0.0 } else { 2.0 };
                let mut particles = Particles::new();
                particles.attack(&world, &player, 90000);
                let (born, waves, norms) = our_births(&mut particles, &world, geometry);
                let (vanilla, vanilla_waves, vanilla_norms) =
                    recorded_births(&trace, start, geometry);
                assert!(
                    same_sprites(born, vanilla),
                    "{name} at tick {start}: ours {born:?}, vanilla {vanilla:?}"
                );
                assert_eq!(waves[2], 0, "{name}");
                let emitters = born.iter().filter(|count| **count > 0).count();
                if emitters == 0 {
                    assert!(vanilla_waves == [0, 0], "{name}");
                } else {
                    assert!((2..=32).contains(&waves[0]), "{name}");
                    assert!((1..=16).contains(&waves[1]), "{name}");
                    assert!((2..=32).contains(&vanilla_waves[0]), "{name}");
                    assert!((1..=16).contains(&vanilla_waves[1]), "{name}");
                }
                let mean = |norms: &[f64]| norms.iter().sum::<f64>() / norms.len().max(1) as f64;
                assert!(
                    norms.is_empty() || (0.55..=0.95).contains(&mean(&norms)),
                    "{name}"
                );
                assert!(
                    vanilla_norms.is_empty() || (0.55..=0.95).contains(&mean(&vanilla_norms)),
                    "{name}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn animation_packets_on_every_mob_match_the_vanilla_recordings() -> anyhow::Result<()> {
        let cases = [
            (
                include_str!("../tests/fixtures/critical_animation_zombie.json"),
                54,
            ),
            (
                include_str!("../tests/fixtures/critical_animation_skeleton.json"),
                51,
            ),
            (
                include_str!("../tests/fixtures/critical_animation_spider.json"),
                52,
            ),
            (
                include_str!("../tests/fixtures/critical_animation_cavespider.json"),
                59,
            ),
            (
                include_str!("../tests/fixtures/critical_animation_silverfish.json"),
                60,
            ),
            (
                include_str!("../tests/fixtures/critical_animation_endermite.json"),
                67,
            ),
            (
                include_str!("../tests/fixtures/critical_animation_pig.json"),
                90,
            ),
        ];
        for (trace, mob) in cases {
            let trace: Value = serde_json::from_str(trace)?;
            let name = trace["scenario"].as_str().unwrap_or_default().to_owned();
            let geometry = geometry_of(&trace)?;
            let kind = EntityKind::Mob { kind: mob };
            assert_eq!(
                entity_dimensions(kind),
                (geometry.width, geometry.height),
                "{name}"
            );
            let world = target_of(kind);
            for (start, animation, cell) in
                [(1, ANIMATION_CRITICAL, 0), (5, ANIMATION_MAGIC_CRITICAL, 1)]
            {
                let mut particles = Particles::new();
                particles.apply(
                    &[ParticleEvent::Animation {
                        entity: 90000,
                        kind: animation,
                    }],
                    [0.0; 3],
                    &world,
                );
                let (born, waves, _) = our_births(&mut particles, &world, geometry);
                let (vanilla, vanilla_waves, _) = recorded_births(&trace, start, geometry);
                let mut expected = [0; 2];
                expected[cell] = 1;
                assert!(same_sprites(born, expected), "{name}");
                assert!(same_sprites(vanilla, expected), "{name}");
                assert_eq!(waves[2], 0, "{name}");
                assert!((2..=32).contains(&waves[0]) && (1..=16).contains(&waves[1]));
                assert!(
                    (2..=32).contains(&vanilla_waves[0]) && (1..=16).contains(&vanilla_waves[1])
                );
            }
        }
        Ok(())
    }

    #[test]
    fn own_hits_on_mobs_show_only_when_always_show_is_on() {
        let mut world = target_of(EntityKind::Mob { kind: 54 });
        holding(&mut world, Some(SHARPNESS));
        let player = falling_player();
        let mut vanilla = Particles::new();
        vanilla.attack(&world, &player, 90000);
        assert!(vanilla.system.is_empty());
        let mut shown = Particles::new();
        shown.hit_style = crit_style(1, 1, true, 1.0);
        shown.attack(&world, &player, 90000);
        assert!(sparks(&shown, [1, 4]) > 0 && sparks(&shown, [2, 4]) > 0);
    }

    #[test]
    fn plain_crit_on_a_player_needs_air_and_no_blindness() {
        let mut world = target_world(true);
        let mut player = falling_player();
        let hit = |world: &World, player: &Player| {
            let mut particles = Particles::new();
            particles.attack(world, player, 90000);
            (
                sparks(&particles, [1, 4]) > 0,
                sparks(&particles, [2, 4]) > 0,
            )
        };
        assert_eq!(hit(&world, &player), (true, true));
        player.in_water = true;
        assert_eq!(hit(&world, &player), (false, true));
        player.in_water = false;
        world.effects.apply(mako_world::inventory::Effect {
            id: BLINDNESS,
            amplifier: 0,
            duration: 100,
        });
        assert_eq!(hit(&world, &player), (false, true));
    }

    #[test]
    fn potion_colour_mixes_effects_by_amplifier_like_vanilla() {
        let mut effects = Effects::default();
        assert_eq!(potion_colour(&effects), 0);
        effects.apply(mako_world::inventory::Effect {
            id: 1,
            amplifier: 0,
            duration: 100,
        });
        assert_eq!(potion_colour(&effects), 0x7cafc6);
        effects.apply(mako_world::inventory::Effect {
            id: 5,
            amplifier: 1,
            duration: 100,
        });
        let mixed = potion_colour(&effects);
        let red = |c: i32| (c >> 16) & 0xff;
        assert_eq!(red(mixed), ((0x7c as f32 + 2.0 * 0x93 as f32) / 3.0) as i32);
    }

    #[test]
    fn own_potion_swirls_show_about_every_second_tick() {
        let mut particles = Particles::new();
        let world = World::new();
        let player = Player::new(0.5, 4.0, 0.5, 0.0, 0.0);
        particles.entity_effects(&world, &player);
        assert!(particles.system.is_empty());
        particles.own_potion.colour = 0x7cafc6;
        for _ in 0..40 {
            particles.entity_effects(&world, &player);
        }
        assert!((10..=30).contains(&particles.system.len()));
        particles.clear();
        particles.own_potion = OwnPotion {
            colour: 0x7cafc6,
            ambient: false,
            invisible: true,
        };
        for _ in 0..40 {
            particles.entity_effects(&world, &player);
        }
        assert!(particles.system.len() < 10);
    }

    #[test]
    fn explosion_event_spawns_particles() {
        let mut particles = Particles::new();
        particles.apply(
            &[ParticleEvent::Explosion {
                center: [0.0, 5.0, 0.0],
                radius: 4.0,
                blocks: vec![(1, 5, 0)],
            }],
            [0.0; 3],
            &World::new(),
        );
        assert_eq!(particles.system.len(), 2);
        assert_eq!(particles.system.emitter_count(), 1);
    }
}
