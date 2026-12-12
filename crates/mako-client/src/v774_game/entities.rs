//! v774 entity presentation: turns the tracked entity store into mesh vertices
//! for the shared entity pass, with vanilla-style motion smoothing, texture
//! cell management and skin loading the way the 1.8.9 path loads skins.

mod armour;
mod dropped;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use glam::{DVec3, Mat4, Vec3};
use mako_assets::{HeldSprite, Image, MAX_TEXTURE_BYTES, player_skin};
use mako_auth::{Auth, Endpoints, texture_hash};
use mako_protocol::play::players::parse_textures;
use mako_protocol::v774::login::ProfileProperty;
use mako_render::v774::{
    ARMOUR_TEX_SIZE, ArmourPiece, EntityMeshV774, MAX_PARTS, MOB_MODELS, MobModel, MobPose,
    SHEET_SLOTS, mob_model,
};
use mako_render::{Camera, Frustum};
use mako_world::SkinModel;
use mako_world_v774::{MotionEvent, Motions, World};
use rustc_hash::FxHashMap;

use crate::skins::cache_dir;

pub use armour::armour_textures;
use dropped::{DroppedItems, ITEM_ENTITY, ItemLook, MAIN_HAND, OFF_HAND, stack_of};

pub const SKIN_RING_SLOTS: usize = 32;
const CULL_HALF: f32 = 1.5;
const CULL_BELOW: f32 = 1.0;
const CULL_ABOVE: f32 = 3.0;
const DISTANCE_MARGIN: f32 = 16.0;
const MAX_LOADED_SKINS: usize = 256;
const MAX_PARSED_SKINS: usize = 1024;

pub const ALEX_TEXTURE: &str = "assets/minecraft/textures/entity/player/slim/alex.png";

fn overlay_count() -> u16 {
    MOB_MODELS
        .iter()
        .filter(|m| m.overlay_texture.is_some())
        .count() as u16
}

fn model_count() -> u16 {
    MOB_MODELS.len() as u16
}

pub fn mob_base_slot(index: usize) -> u16 {
    index as u16
}

pub fn mob_overlay_slot(index: usize) -> Option<u16> {
    let mut next = model_count();
    for (i, model) in MOB_MODELS.iter().enumerate() {
        if model.overlay_texture.is_some() {
            if i == index {
                return Some(next);
            }
            next += 1;
        }
    }
    None
}

pub fn alex_slot() -> u16 {
    model_count() + overlay_count()
}

pub fn skin_ring_start() -> u16 {
    alex_slot() + 1
}

pub fn texture_plan() -> Vec<(u16, &'static str, [u32; 2])> {
    let mut plan = Vec::new();
    for (i, model) in MOB_MODELS.iter().enumerate() {
        plan.push((mob_base_slot(i), model.texture, model.tex_size));
        if let (Some(slot), Some(path)) = (mob_overlay_slot(i), model.overlay_texture) {
            plan.push((slot, path, model.tex_size));
        }
    }
    plan.push((alex_slot(), ALEX_TEXTURE, [64, 64]));
    debug_assert!(
        usize::from(dropped::item_ring_start()) + dropped::ITEM_RING_SLOTS
            <= usize::from(SHEET_SLOTS)
    );
    plan
}

/// The texture cell of the held item's private atlas.
pub fn held_item_slot() -> u16 {
    skin_ring_start() + SKIN_RING_SLOTS as u16
}

pub fn steve_slot() -> u16 {
    MOB_MODELS
        .iter()
        .position(|m| m.name == "minecraft:player")
        .unwrap_or(0) as u16
}

fn default_slot(uuid: u128) -> u16 {
    let bits = (uuid >> 64) as u64 ^ uuid as u64;
    let hash = (bits >> 32) as i32 ^ bits as i32;
    if hash & 1 == 1 {
        alex_slot()
    } else {
        steve_slot()
    }
}

/// The default skin a player without a downloaded one wears, the way the
/// entity renderer picks it.
pub fn default_skin_model(uuid: u128) -> SkinModel {
    if default_slot(uuid) == alex_slot() {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    }
}

enum SkinState {
    Loading,
    Ready(u16),
    Missing,
}

struct Done {
    hash: String,
    image: Option<Image>,
}

struct Job {
    hash: String,
    url: String,
}

fn read_cached(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXTURE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_TEXTURE_BYTES).then_some(bytes)
}

fn write_cached(path: &Path, bytes: &[u8]) {
    let Some(dir) = path.parent() else { return };
    let temp = path.with_extension("part");
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&temp, bytes))
        .and_then(|()| std::fs::rename(&temp, path));
    if let Err(error) = written {
        log::debug!("cannot cache a skin: {error}");
        let _ = std::fs::remove_file(&temp);
    }
}

fn load_skin(auth: Option<&Auth>, cache: Option<&Path>, job: &Job) -> Option<Image> {
    let path = cache.map(|dir| dir.join("skins").join(format!("{}.png", job.hash)));
    if let Some(path) = &path
        && let Some(bytes) = read_cached(path)
    {
        if let Ok(image) = player_skin(&bytes) {
            return Some(image);
        }
        let _ = std::fs::remove_file(path);
    }
    let bytes = match auth?.fetch_skin(&job.url) {
        Ok(bytes) => bytes,
        Err(error) => {
            log::debug!("cannot download a v774 skin: {error}");
            return None;
        }
    };
    let image = player_skin(&bytes).ok()?;
    if let Some(path) = &path {
        write_cached(path, &bytes);
    }
    Some(image)
}

fn spawn_worker(cache: Option<PathBuf>, done: &Sender<Done>) -> Option<Sender<Job>> {
    let (jobs, rx) = channel::<Job>();
    let done = done.clone();
    let spawned = std::thread::Builder::new()
        .name("mako-v774-skins".into())
        .spawn(move || {
            let auth = Auth::new(Endpoints::default()).ok();
            while let Ok(job) = rx.recv() {
                let image = load_skin(auth.as_ref(), cache.as_deref(), &job);
                if done
                    .send(Done {
                        hash: job.hash,
                        image,
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
    spawned.is_ok().then_some(jobs)
}

pub struct EntityTextures {
    states: FxHashMap<String, SkinState>,
    jobs: Option<Sender<Job>>,
    done_tx: Sender<Done>,
    done: Receiver<Done>,
    ring: [Option<(String, u64)>; SKIN_RING_SLOTS],
    ring_cursor: usize,
    frame: u64,
    cache: Option<PathBuf>,
    uploads: Vec<(u16, Image)>,
    faces: Vec<(String, Image, Image)>,
}

impl Default for EntityTextures {
    fn default() -> Self {
        let (done_tx, rx) = channel();
        Self {
            states: FxHashMap::default(),
            jobs: None,
            done_tx,
            done: rx,
            ring: [const { None }; SKIN_RING_SLOTS],
            ring_cursor: 0,
            frame: 0,
            cache: cache_dir(),
            uploads: Vec::new(),
            faces: Vec::new(),
        }
    }
}

impl EntityTextures {
    fn ring_slot(index: usize) -> u16 {
        skin_ring_start() + index as u16
    }

    pub fn skin_slot(&mut self, url: &str) -> Option<u16> {
        let hash = texture_hash(url)?;
        self.frame = self.frame.wrapping_add(1);
        match self.states.get(hash) {
            Some(SkinState::Ready(slot)) => {
                let slot = *slot;
                let index = usize::from(slot - skin_ring_start());
                if let Some((_, used)) = &mut self.ring[index] {
                    *used = self.frame;
                }
                Some(slot)
            }
            Some(_) => None,
            None => {
                if self.states.len() >= MAX_LOADED_SKINS {
                    return None;
                }
                if self.jobs.is_none() {
                    self.jobs = spawn_worker(self.cache.clone(), &self.done_tx);
                }
                let job = Job {
                    hash: hash.to_string(),
                    url: url.to_string(),
                };
                let sent = self.jobs.as_ref().is_some_and(|j| j.send(job).is_ok());
                let state = if sent {
                    SkinState::Loading
                } else {
                    SkinState::Missing
                };
                self.states.insert(hash.to_string(), state);
                None
            }
        }
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        while let Ok(done) = self.done.try_recv() {
            let Some(image) = done.image else {
                self.states.insert(done.hash, SkinState::Missing);
                continue;
            };
            let index = self.ring_cursor;
            self.ring_cursor = (self.ring_cursor + 1) % SKIN_RING_SLOTS;
            if let Some((old, _)) = &self.ring[index]
                && *old != done.hash
            {
                self.states.remove(old);
            }
            let slot = Self::ring_slot(index);
            if let Some((face, hat)) = crate::heads::face_layers(&image) {
                self.faces.push((done.hash.clone(), face, hat));
            }
            self.ring[index] = Some((done.hash.clone(), self.frame));
            self.states.insert(done.hash, SkinState::Ready(slot));
            self.uploads.push((slot, image));
        }
        self.uploads.drain(..)
    }
}

/// A player's `textures` property, decoded once.
struct ParsedSkin {
    /// The property value this was decoded from.
    value: String,
    url: Option<String>,
    model: SkinModel,
}

/// The decoded `textures` property of each player, so the base64 JSON is
/// only parsed again when a Player Info update brings a different value.
#[derive(Default)]
struct SkinProperties {
    parsed: FxHashMap<u128, ParsedSkin>,
}

impl SkinProperties {
    fn get(&mut self, uuid: u128, properties: &[ProfileProperty]) -> Option<&ParsedSkin> {
        let value = &properties.iter().find(|p| p.name == "textures")?.value;
        let fresh = self
            .parsed
            .get(&uuid)
            .is_some_and(|parsed| parsed.value == *value);
        if !fresh {
            if self.parsed.len() >= MAX_PARSED_SKINS {
                self.parsed.clear();
            }
            let textures = parse_textures(value);
            self.parsed.insert(
                uuid,
                ParsedSkin {
                    value: value.clone(),
                    model: textures.as_ref().map_or(SkinModel::Classic, |t| t.model),
                    url: textures.and_then(|t| t.skin_url),
                },
            );
        }
        self.parsed.get(&uuid)
    }
}

#[derive(Default)]
pub struct EntitiesV774Client {
    pub motions: Motions,
    textures: EntityTextures,
    skins: SkinProperties,
    dropped: DroppedItems,
    quads: Vec<mako_render::v774::MobQuad>,
    armour_quads: Vec<mako_render::v774::MobQuad>,
    part_mats: PartMats,
}

/// A dye overlay sits this far above its base layer, so the two never z-fight.
const ARMOUR_OVERLAY_GROW: f32 = 0.01;

/// The part matrices of the last model drawn, to hang held items on its arms.
struct PartMats([Mat4; MAX_PARTS]);

impl Default for PartMats {
    fn default() -> Self {
        Self([Mat4::IDENTITY; MAX_PARTS])
    }
}

pub struct EntityScene<'a> {
    pub world: &'a World,
    pub camera: &'a Camera,
    pub aspect: f32,
    pub dt: f32,
    pub local_id: i32,
    pub render_distance: u32,
}

impl EntitiesV774Client {
    pub fn clear(&mut self) {
        self.motions.clear();
    }

    pub fn event(&mut self, id: i32, event: MotionEvent) {
        self.motions.event(id, event);
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.textures.drain_uploads()
    }

    /// The face and hat of every skin that finished loading since the last
    /// call, keyed by texture hash, for the tab list heads.
    pub fn drain_faces(&mut self) -> std::vec::Drain<'_, (String, Image, Image)> {
        self.textures.faces.drain(..)
    }

    /// Starts loading a skin that is only shown as a face (the tab list).
    pub fn request_skin(&mut self, uuid: u128, properties: &[ProfileProperty]) {
        if let Some(url) = self
            .skins
            .get(uuid, properties)
            .and_then(|parsed| parsed.url.as_deref())
        {
            let _ = self.textures.skin_slot(url);
        }
    }

    /// Gives the dropped items near `center` a texture cell; `bake` loads an
    /// item the first time it is seen.
    pub fn prepare_items(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        bake: &mut dyn FnMut(&str) -> Option<HeldSprite>,
    ) {
        self.dropped.prepare(world, center, range, bake);
    }

    pub fn drain_item_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.dropped.drain_uploads()
    }

    /// The texture cell and arm model of the local player's skin: the
    /// downloaded skin once it is ready, the default Steve or Alex until then.
    pub fn own_skin(&mut self, world: &World, uuid: u128) -> (u16, SkinModel) {
        let parsed = world
            .players
            .get(uuid)
            .and_then(|info| self.skins.get(uuid, &info.properties));
        let model = parsed.map_or(SkinModel::Classic, |p| p.model);
        let url = parsed.and_then(|p| p.url.as_deref());
        match url.and_then(|url| self.textures.skin_slot(url)) {
            Some(slot) => (slot, model),
            None if default_slot(uuid) == alex_slot() => (alex_slot(), SkinModel::Slim),
            None => (steve_slot(), SkinModel::Classic),
        }
    }

    fn brightness(world: &World, pos: Vec3) -> f32 {
        let x = pos.x.floor() as i32;
        let y = (pos.y + 1.0).floor() as i32;
        let z = pos.z.floor() as i32;
        let sky = world.sky_light(x, y, z).unwrap_or(15);
        let block = world.block_light(x, y, z).unwrap_or(0);
        f32::from(sky.max(block)) / 15.0
    }

    fn model_index(model: &MobModel) -> usize {
        MOB_MODELS
            .iter()
            .position(|m| m.name == model.name)
            .unwrap_or(0)
    }

    pub fn fill(&mut self, scene: &EntityScene<'_>, mesh: &mut EntityMeshV774) {
        let world = scene.world;
        let camera = scene.camera;
        mesh.clear();
        // Positions below are relative to the render origin (f64 maths).
        mesh.set_origin(camera.render_origin());
        self.motions.track(&world.entities);
        self.motions.advance(scene.dt, &world.entities);
        if world.entities.is_empty() {
            return;
        }
        let max_distance = scene.render_distance as f32 * 16.0 + DISTANCE_MARGIN;
        let view_proj =
            camera.relative_view_proj_reaching(scene.aspect, Mat4::IDENTITY, max_distance);
        let frustum = Frustum::from_view_proj(&view_proj);
        let origin = camera.render_origin().as_dvec3();
        let eye = camera.eye_offset();
        let margin = Vec3::new(CULL_HALF, 0.0, CULL_HALF);
        for entity in world.entities.iter() {
            if entity.id == scene.local_id || entity.is_invisible() {
                continue;
            }
            let Some(name) = world.entity_name(entity.id) else {
                continue;
            };
            let is_item = name == ITEM_ENTITY;
            let model = mob_model(name);
            if model.is_none() && !is_item {
                continue;
            }
            let Some(pose) = self.motions.sample(entity.id) else {
                continue;
            };
            let absolute = DVec3::new(pose.position[0], pose.position[1], pose.position[2]);
            let position = (absolute - origin).as_vec3();
            if position.distance_squared(eye) > max_distance * max_distance {
                continue;
            }
            if !frustum.intersects_aabb(
                position - margin - Vec3::Y * CULL_BELOW,
                position + margin + Vec3::Y * CULL_ABOVE,
            ) {
                continue;
            }
            let brightness = Self::brightness(world, absolute.as_vec3());
            if is_item {
                if let Some(stack) = stack_of(entity)
                    && let Some(item) = world.item_name(stack.item_id)
                {
                    let look = ItemLook {
                        count: stack.count,
                        uuid: entity.uuid,
                        position,
                        age: pose.age,
                        brightness,
                    };
                    self.dropped.draw(item, &look, mesh);
                }
                continue;
            }
            let Some(model) = model else {
                continue;
            };
            let index = Self::model_index(model);
            let (slot, tex_size) = if model.name == "minecraft:player" {
                let slot = world
                    .players
                    .get(entity.uuid)
                    .and_then(|info| self.skins.get(entity.uuid, &info.properties))
                    .and_then(|parsed| parsed.url.as_deref())
                    .and_then(|url| self.textures.skin_slot(url))
                    .unwrap_or_else(|| default_slot(entity.uuid));
                (slot, [64, 64])
            } else {
                (mob_base_slot(index), model.tex_size)
            };
            let held = |hand| {
                entity
                    .equipment
                    .get(&hand)
                    .filter(|stack| !stack.is_empty())
                    .and_then(|stack| world.item_name(stack.item_id))
            };
            let hands = [held(MAIN_HAND), held(OFF_HAND)];
            let mob_pose = MobPose {
                holding: hands.map(|item| item.is_some()),
                position,
                body_yaw: pose.body_yaw,
                head_yaw: pose.head_yaw,
                head_pitch: pose.pitch,
                limb_swing: pose.limb_swing,
                limb_amount: pose.limb_amount,
                age: pose.age,
                swing: pose.swing,
                on_ground: entity.on_ground,
            };
            model.quads_and_parts(&mob_pose, &mut self.quads, &mut self.part_mats.0);
            mesh.push(&self.quads, false, slot, tex_size, brightness, pose.hurt);
            if let Some(overlay) = mob_overlay_slot(index) {
                mesh.push(&self.quads, true, overlay, tex_size, brightness, pose.hurt);
            }
            for piece in ArmourPiece::ALL {
                let Some(stack) = entity
                    .equipment
                    .get(&armour::equipment_slot(piece))
                    .filter(|stack| !stack.is_empty())
                else {
                    continue;
                };
                let Some(worn) = world
                    .item_name(stack.item_id)
                    .and_then(|item| armour::worn(item, stack, piece))
                else {
                    continue;
                };
                let mats = &self.part_mats.0;
                if !model.armour_quads(mats, piece, 0.0, &mut self.armour_quads) {
                    break;
                }
                let quads = &self.armour_quads;
                mesh.push_tinted(
                    quads,
                    false,
                    worn.cell,
                    ARMOUR_TEX_SIZE,
                    brightness,
                    pose.hurt,
                    worn.tint,
                );
                if let Some(overlay) = worn.overlay {
                    model.armour_quads(mats, piece, ARMOUR_OVERLAY_GROW, &mut self.armour_quads);
                    let quads = &self.armour_quads;
                    mesh.push(
                        quads,
                        false,
                        overlay,
                        ARMOUR_TEX_SIZE,
                        brightness,
                        pose.hurt,
                    );
                }
            }
            // The main hand is the right arm (a left-handed main arm in the
            // player's Client Information is not read yet).
            for (item, arm, left) in [(hands[0], "right_arm", false), (hands[1], "left_arm", true)]
            {
                if let (Some(item), Some(part)) = (item, model.part_index(arm)) {
                    let matrix = self.part_mats.0[part];
                    self.dropped.draw_held(item, matrix, left, brightness, mesh);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::entities::LpVec3;
    use mako_protocol::v774::entities::clientbound::SpawnEntity;

    use mako_protocol::v774::slot::Slot;

    use super::*;

    fn spawn(id: i32, uuid: u128, kind: i32, x: f64, y: f64, z: f64) -> SpawnEntity {
        SpawnEntity {
            entity_id: id,
            uuid,
            kind,
            position: [x, y, z],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        }
    }

    #[test]
    fn texture_plan_covers_models_overlays_alex_and_the_ring() {
        let plan = texture_plan();
        let mut slots: Vec<u16> = plan.iter().map(|(slot, _, _)| *slot).collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), plan.len(), "slots must be unique");
        let count = model_count() + overlay_count() + 1;
        assert_eq!(slots.len(), usize::from(count));
        assert!(skin_ring_start() as usize + SKIN_RING_SLOTS <= usize::from(SHEET_SLOTS));
        assert!(skin_ring_start() > alex_slot());
        assert!(held_item_slot() >= skin_ring_start() + SKIN_RING_SLOTS as u16);
        assert!(plan.iter().any(|(_, path, _)| *path == ALEX_TEXTURE));
    }

    #[test]
    fn default_slot_picks_steve_or_alex_by_uuid_parity() {
        let mut steve = 0;
        let mut alex = 0;
        for uuid in 0..64u128 {
            match default_slot(uuid) {
                s if s == steve_slot() => steve += 1,
                s if s == alex_slot() => alex += 1,
                other => panic!("unexpected slot {other}"),
            }
        }
        assert!(steve > 0 && alex > 0);
    }

    fn world_with_entities() -> World {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let registries = vec![Registry {
            id: "minecraft:entity_type".into(),
            entries: MOB_MODELS
                .iter()
                .map(|m| RegistryEntry {
                    id: m.name.into(),
                    data: None,
                })
                .collect(),
        }];
        world.registries = mako_world_v774::RegistryLookups::from_registries(&registries, &[])
            .expect("valid registry");
        let zombie = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:zombie")
            .unwrap() as i32;
        let player = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:player")
            .unwrap() as i32;
        world.entities.spawn(&spawn(1, 10, zombie, 2.0, 64.0, 0.0));
        world.entities.spawn(&spawn(2, 11, player, 4.0, 64.0, 0.0));
        world
            .entities
            .spawn(&spawn(3, 12, zombie + 1000, 6.0, 64.0, 0.0));
        world
            .entities
            .spawn(&spawn(4, 13, zombie, 500.0, 64.0, 0.0));
        world
    }

    #[test]
    fn fill_skips_unknown_kinds_the_local_player_and_out_of_range_entities() {
        let world = world_with_entities();
        let zombie_quads = mob_model("minecraft:zombie").unwrap().quad_count();
        let player_quads = mob_model("minecraft:player").unwrap().quad_count();

        let mut client = EntitiesV774Client::default();
        let facing_entities =
            Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        assert!(facing_entities.forward().x > 0.9);
        let mut mesh = EntityMeshV774::default();
        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_entities,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), zombie_quads + player_quads);

        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_entities,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 1,
                render_distance: 8,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), player_quads);

        let facing_away = Camera::new(Vec3::new(0.0, 64.0, 0.0), std::f32::consts::FRAC_PI_2, 0.0);
        assert!(facing_away.forward().x < -0.9);
        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_away,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
            },
            &mut mesh,
        );
        assert!(mesh.is_empty());
    }

    #[test]
    fn fill_culls_beyond_render_distance_and_tracks_spawns_and_removes() {
        let mut world = world_with_entities();
        let zombie_quads = mob_model("minecraft:zombie").unwrap().quad_count();
        let player_quads = mob_model("minecraft:player").unwrap().quad_count();
        let mut client = EntitiesV774Client::default();
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut mesh = EntityMeshV774::default();
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 1,
            },
            &mut mesh,
        );
        assert_eq!(
            mesh.quad_count(),
            zombie_quads + player_quads,
            "render distance 1 keeps the close zombie and player but culls the one 500 blocks away"
        );

        let zombie = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:zombie")
            .unwrap() as i32;
        world.entities.spawn(&spawn(5, 14, zombie, 8.0, 64.0, 0.0));
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), zombie_quads * 2 + player_quads);
        world.entities.remove(
            &mako_protocol::v774::entities::clientbound::RemoveEntities {
                entity_ids: vec![5],
            },
        );
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), zombie_quads + player_quads);
    }

    #[test]
    fn dropped_items_fill_the_mesh_once_prepared() {
        use mako_assets::{HELD_ATLAS, HeldModel, HeldQuad, ItemDisplay};
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::EntityDataValue;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;

        let entry = |id: &str| RegistryEntry {
            id: id.into(),
            data: None,
        };
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[
                Registry {
                    id: "minecraft:entity_type".into(),
                    entries: vec![entry("minecraft:player"), entry("minecraft:item")],
                },
                Registry {
                    id: "minecraft:item".into(),
                    entries: vec![entry("minecraft:air"), entry("minecraft:stone")],
                },
            ],
            &[],
        )
        .expect("valid registry");
        world.entities.spawn(&spawn(7, 70, 1, 2.0, 64.0, 0.0));
        let mut sprite_for = |_: &str| {
            Some(HeldSprite {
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
                },
                atlas: Image {
                    width: HELD_ATLAS,
                    height: HELD_ATLAS,
                    rgba: vec![255; (HELD_ATLAS * HELD_ATLAS * 4) as usize],
                },
            })
        };
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        fn scene<'a>(world: &'a World, camera: &'a Camera) -> EntityScene<'a> {
            EntityScene {
                world,
                camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
            }
        }
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        client.fill(&scene(&world, &camera), &mut mesh);
        assert!(mesh.is_empty(), "no stack yet");

        world.entities.apply_metadata(&SetEntityData {
            entity_id: 7,
            entries: vec![EntityDataEntry {
                index: 8,
                value: EntityDataValue::ItemStack(Box::new(Slot {
                    count: 20,
                    item_id: 1,
                    ..Default::default()
                })),
            }],
        });
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        assert_eq!(client.drain_item_uploads().count(), 1);
        client.fill(&scene(&world, &camera), &mut mesh);
        assert_eq!(
            mesh.quad_count(),
            3,
            "twenty items are drawn as three copies"
        );
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        assert_eq!(client.drain_item_uploads().count(), 0, "baked only once");
    }

    #[test]
    fn brightness_uses_the_better_of_sky_and_block_light() {
        let world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let bright = EntitiesV774Client::brightness(&world, Vec3::new(0.0, 64.0, 0.0));
        assert_eq!(bright, 1.0);
    }

    fn textures_property(json: &str) -> Vec<ProfileProperty> {
        use base64::Engine;
        vec![ProfileProperty {
            name: "textures".into(),
            value: base64::engine::general_purpose::STANDARD.encode(json),
            signature: None,
        }]
    }

    #[test]
    fn skin_properties_are_decoded_once_and_again_when_they_change() {
        let mut skins = SkinProperties::default();
        let classic = textures_property(
            r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/aa11"}}}"#,
        );
        let parsed = skins.get(5, &classic).expect("decoded");
        assert_eq!(
            parsed.url.as_deref(),
            Some("http://textures.minecraft.net/texture/aa11")
        );
        assert_eq!(parsed.model, SkinModel::Classic);
        // A stale entry would keep the old url: the cache must follow the value.
        let slim = textures_property(
            r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/bb22","metadata":{"model":"slim"}}}}"#,
        );
        let parsed = skins.get(5, &slim).expect("decoded");
        assert_eq!(
            parsed.url.as_deref(),
            Some("http://textures.minecraft.net/texture/bb22")
        );
        assert_eq!(parsed.model, SkinModel::Slim);
        assert_eq!(skins.parsed.len(), 1);
        let again = skins.get(5, &slim).expect("cached");
        assert_eq!(again.model, SkinModel::Slim);
        assert!(skins.get(6, &[]).is_none(), "no textures property");
        let broken = vec![ProfileProperty {
            name: "textures".into(),
            value: "not base64".into(),
            signature: None,
        }];
        let parsed = skins
            .get(7, &broken)
            .expect("kept so it is not parsed again");
        assert_eq!(parsed.url, None);
    }
}
