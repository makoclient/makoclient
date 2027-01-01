//! Meshes of many mobs or players, built on several threads when there are enough of them.

use std::sync::OnceLock;

use glam::Vec3;
use rayon::prelude::*;

use crate::ARMOUR_SLOTS;
use crate::entities::{Armour, EntityMesh, HeadItem, HeldItem, PlayerInstance, WornModel};
use crate::mob_model::{MobInstance, Posed};

/// Below this many mobs the calling thread builds them itself.
const PARALLEL_FROM: usize = 64;
/// The same for players, who have far more boxes and quads each than most mobs.
const PLAYERS_PARALLEL_FROM: usize = 24;
/// More chunks than threads, so a thread on a slow or busy core does not hold the frame back.
const CHUNKS_PER_THREAD: usize = 4;
/// Fewer mobs than this are not worth handing to a thread.
const SMALLEST_CHUNK: usize = 32;
const SMALLEST_PLAYER_CHUNK: usize = 8;
const MAX_THREADS: usize = 6;

#[derive(Debug, Clone, Copy)]
pub struct MobBeam {
    pub from: Vec3,
    pub to: Vec3,
    pub progress: f32,
    pub time: f32,
}

/// Everything of one mob that goes into the mesh, apart from its labels.
#[derive(Debug, Clone, Copy)]
pub struct MobDraw<'a> {
    pub mob: MobInstance,
    /// The body itself; an invisible mob still shows what it holds and wears.
    pub body: bool,
    pub held: Option<HeldItem<'a>>,
    pub rose: Option<HeldItem<'a>>,
    pub mushrooms: Option<HeldItem<'a>>,
    pub armour: Option<[Option<Armour>; ARMOUR_SLOTS]>,
    pub crown: Option<HeadItem<'a>>,
    pub beam: Option<MobBeam>,
    pub carried: Option<HeldItem<'a>>,
}

impl MobDraw<'_> {
    pub fn new(mob: MobInstance) -> Self {
        Self {
            mob,
            body: true,
            held: None,
            rose: None,
            mushrooms: None,
            armour: None,
            crown: None,
            beam: None,
            carried: None,
        }
    }

    fn draw(&self, mesh: &mut EntityMesh) {
        let p = &self.mob;
        let posed = Posed::new(p);
        if self.body {
            mesh.mob_body(p, &posed);
        }
        if let Some(held) = &self.held {
            mesh.held_by(p, &posed, held);
        }
        if let Some(rose) = &self.rose {
            mesh.rose_of(p, &posed, rose);
        }
        if let Some(mushroom) = &self.mushrooms {
            mesh.mushrooms_on(p, &posed, mushroom);
        }
        if let Some(armour) = &self.armour {
            mesh.armour_on(p, &posed, armour);
        }
        if let Some(crown) = &self.crown {
            mesh.crown_on(p, &posed, crown);
        }
        if let Some(beam) = self.beam {
            mesh.guardian_beam(beam.from, beam.to, beam.progress, beam.time);
        }
        if let Some(block) = &self.carried {
            mesh.carried_by(p, &posed, block);
        }
    }
}

/// Everything of one other player that goes into the mesh, apart from the labels.
#[derive(Debug, Clone)]
pub struct PlayerDraw<'a> {
    pub player: PlayerInstance,
    pub held: Option<HeldItem<'a>>,
    pub crown: Option<HeadItem<'a>>,
    pub hat: Option<WornModel>,
    /// Where the head of the bed is, while the player sleeps in one.
    pub bed: Option<[f32; 2]>,
    /// Stuck arrows and the seed that places them.
    pub arrows: (u8, i32),
    pub lamp: crate::daylight::Lamp,
    pub ghost: bool,
}

impl PlayerDraw<'_> {
    pub fn new(player: PlayerInstance) -> Self {
        Self {
            player,
            held: None,
            crown: None,
            hat: None,
            bed: None,
            arrows: (0, 0),
            lamp: crate::daylight::Lamp::FULL,
            ghost: false,
        }
    }

    fn draw(&self, mesh: &mut EntityMesh) {
        let (held, crown) = (self.held.as_ref(), self.crown.as_ref());
        mesh.set_lamp(self.lamp);
        mesh.set_ghost(self.ghost);
        if let Some(hat) = &self.hat {
            mesh.wear(hat.clone());
        }
        match self.bed {
            Some(bed) => mesh.player_sleeping_dressed(&self.player, held, crown, bed),
            None => mesh.player_dressed(&self.player, held, crown),
        }
        let (count, seed) = self.arrows;
        mesh.stuck_arrows(&self.player, count, seed);
        mesh.set_ghost(false);
        mesh.set_lamp([1.0; 3]);
    }
}

/// The threads that build large crowds, started on first use.
#[derive(Debug, Default)]
pub struct MobCrowd {
    /// `None` sizes the pool from the machine when it is started.
    threads: Option<usize>,
    pool: OnceLock<Option<rayon::ThreadPool>>,
    /// Last frame's lists, empty, kept for their memory.
    spare: Vec<MobDraw<'static>>,
    spare_players: Vec<PlayerDraw<'static>>,
}

impl MobCrowd {
    /// Builds large crowds on `threads` threads of its own; fewer than two keeps everything on the
    /// calling thread.
    pub fn with_threads(threads: usize) -> Self {
        Self {
            threads: Some(threads),
            ..Self::default()
        }
    }

    /// An empty list to collect the mobs of a frame in; hand it back with `recycle`.
    pub fn list<'a>(&mut self) -> Vec<MobDraw<'a>> {
        std::mem::take(&mut self.spare)
    }

    pub fn recycle(&mut self, mut list: Vec<MobDraw<'_>>) {
        list.clear();
        // Nothing is left to convert: collecting in place only carries the memory over.
        self.spare = list.into_iter().map_while(|_| None).collect();
    }

    /// The same as `list`, for the players of a frame; hand it back with `recycle_players`.
    pub fn player_list<'a>(&mut self) -> Vec<PlayerDraw<'a>> {
        std::mem::take(&mut self.spare_players)
    }

    pub fn recycle_players(&mut self, mut list: Vec<PlayerDraw<'_>>) {
        list.clear();
        self.spare_players = list.into_iter().map_while(|_| None).collect();
    }

    /// Adds the mobs to `mesh`, in every layer in the order of `mobs`.
    pub fn draw(&mut self, mesh: &mut EntityMesh, mobs: &[MobDraw<'_>]) {
        self.spread(mesh, mobs, (PARALLEL_FROM, SMALLEST_CHUNK), MobDraw::draw);
    }

    /// Adds the players to `mesh`, in every layer in the order of `players`. The mesh must hold
    /// no hat that still waits for its player.
    pub fn draw_players(&mut self, mesh: &mut EntityMesh, players: &[PlayerDraw<'_>]) {
        let sizes = (PLAYERS_PARALLEL_FROM, SMALLEST_PLAYER_CHUNK);
        self.spread(mesh, players, sizes, PlayerDraw::draw);
    }

    fn spread<T: Sync>(
        &mut self,
        mesh: &mut EntityMesh,
        items: &[T],
        (parallel_from, smallest_chunk): (usize, usize),
        draw: impl Fn(&T, &mut EntityMesh) + Sync,
    ) {
        // Its own pool: the global one also runs long jobs such as pipeline compiles.
        let threads = self.threads;
        let pool = (items.len() >= parallel_from)
            .then(|| {
                self.pool
                    .get_or_init(|| start(threads.unwrap_or_else(default_threads)))
                    .as_ref()
            })
            .flatten();
        let Some(pool) = pool else {
            for item in items {
                draw(item, mesh);
            }
            return;
        };
        let size = items
            .len()
            .div_ceil(pool.current_num_threads() * CHUNKS_PER_THREAD)
            .max(smallest_chunk);
        let mut parts = mesh.insert_parts(items.len().div_ceil(size));
        pool.install(|| {
            parts
                .par_iter_mut()
                .zip(items.par_chunks(size))
                .for_each(|(part, chunk)| {
                    for item in chunk {
                        draw(item, part);
                    }
                });
        });
        for part in parts {
            part.finish_part();
        }
    }
}

/// Reads the affinity mask and, on Linux, cgroup files, so it is asked once and not per frame.
fn default_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    (cores / 2).min(MAX_THREADS)
}

fn start(threads: usize) -> Option<rayon::ThreadPool> {
    if threads < 2 {
        return None;
    }
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("mako-mobs-{i}"))
        .build()
        .inspect_err(|error| log::warn!("could not start the mob mesh threads: {error}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::{IVec3, Vec3};
    use mako_assets::{HeldModel, HeldQuad, TINT_NONE};
    use mako_world::{SKIN_PARTS_ALL, SkinModel};

    use super::*;
    use crate::cosmetic_model::{Attach, CosmeticModel};
    use crate::entities::{Cape, hd_cape_slot};
    use crate::mob_model::{MobKind, MobLook, mob_kind};
    use crate::player_model::{PartKind, PlayerPose};
    use crate::skin_mesh::{MeshBox, SkinMesh};

    fn model() -> HeldModel {
        let quad = |z: f32, tint: u8| HeldQuad {
            corners: [[0.0, 1.0, z], [1.0, 1.0, z], [1.0, 0.0, z], [0.0, 0.0, z]],
            uv: [[10.0, 20.0], [26.0, 20.0], [26.0, 36.0], [10.0, 36.0]],
            normal: [0.0, 0.0, 1.0],
            tint,
        };
        HeldModel {
            quads: vec![quad(0.53, 0), quad(0.47, TINT_NONE)],
            block: false,
            frame_turned: false,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        }
    }

    fn suit(i: usize) -> [Option<Armour>; ARMOUR_SLOTS] {
        std::array::from_fn(|slot| {
            (!(i + slot).is_multiple_of(5)).then_some(Armour {
                material: ((i / 3 + slot) % 5) as u8,
                dye: i.is_multiple_of(4).then_some(0x0033_66cc),
                enchanted: (i + slot).is_multiple_of(3),
                texture: None,
            })
        })
    }

    fn crowd<'a>(held: HeldItem<'a>) -> Vec<MobDraw<'a>> {
        let kinds: Vec<MobKind> = (0..=u8::MAX).filter_map(mob_kind).collect();
        assert_eq!(kinds.len(), 32);
        (0..kinds.len() * 24)
            .map(|i| {
                let kind = kinds[i % kinds.len()];
                let n = i / kinds.len();
                let look = MobLook {
                    baby: n % 3 == 1,
                    size: (n % 4) as u8,
                    variant: (n % 6) as u8,
                    color: (n % 16) as u8,
                    bits: (n % 8) as u8,
                    health: (n % 20) as f32,
                    marking: (n % 5) as u8,
                    armour: (n % 4) as u8,
                    attacking: n % 2 == 1,
                    armoured: n.is_multiple_of(2),
                    invisible: n % 7 == 3,
                    carried: (n % 2) as u16,
                    carried_meta: 0,
                };
                let at = Vec3::new(i as f32 * 0.7, 64.0, i as f32 * -0.3);
                let mut p = MobInstance::new(kind, look, at);
                let f = i as f32;
                p.body_yaw = f * 37.0;
                p.head_yaw = f * 41.0;
                p.head_pitch = f % 60.0 - 30.0;
                p.limb_swing = f * 0.31;
                p.limb_amount = (n % 3) as f32 * 0.4;
                p.age = f * 1.7;
                p.swing = (n % 4) as f32 * 0.25;
                p.on_ground = n.is_multiple_of(2);
                p.hurt = n % 5 == 2;
                p.death = if n % 6 == 4 { 0.5 } else { 0.0 };
                p.swell = (n % 3) as f32 * 0.35;
                p.shake = (n % 3) as f32 * 0.2;
                p.rear = (n % 2) as f32 * 0.6;
                p.flap = (n % 3) as f32;
                p.graze = (n % 4) as f32 * 9.0;
                p.slam = (n % 3) as f32 * 3.0;
                p.hop = (n % 3) as f32 * 3.0;
                p.rose = (n % 2) as f32;
                p.beg = (n % 2) as f32;
                p.flip = if n % 9 == 8 { 1.0 } else { 0.0 };
                p.light = [0.4 + (n % 3) as f32 * 0.2, 0.7, 1.0].into();
                if i == 100 {
                    p.position.x = f32::NAN;
                }
                if i == 200 {
                    p.head_yaw = f32::INFINITY;
                }
                let enchanted = HeldItem {
                    enchanted: true,
                    ..held
                };
                MobDraw {
                    body: !look.invisible,
                    held: Some(if n.is_multiple_of(2) { held } else { enchanted }),
                    rose: Some(held),
                    mushrooms: (kind == MobKind::Mooshroom).then_some(held),
                    armour: Some(suit(i)),
                    crown: Some(HeadItem {
                        held,
                        skull: n.is_multiple_of(2),
                    }),
                    beam: (kind == MobKind::Guardian).then_some(MobBeam {
                        from: at,
                        to: at + Vec3::new(3.0, 1.0, 2.0),
                        progress: 0.6,
                        time: f,
                    }),
                    carried: (look.carried != 0).then_some(held),
                    ..MobDraw::new(p)
                }
            })
            .collect()
    }

    fn players(mesh: &mut EntityMesh, held: &HeldItem<'_>) {
        for i in 0..24 {
            let player = PlayerInstance {
                position: Vec3::new(i as f32, 64.0, 3.0),
                body_yaw: i as f32 * 23.0,
                pose: PlayerPose {
                    head_yaw: i as f32 * 31.0,
                    limb_swing: i as f32,
                    limb_amount: 0.7,
                    sneaking: i % 4 == 1,
                    ..PlayerPose::default()
                },
                model: if i % 2 == 0 {
                    SkinModel::Classic
                } else {
                    SkinModel::Slim
                },
                textured: i % 5 != 0,
                hurt: i % 3 == 0,
                death: if i == 7 { 0.5 } else { 0.0 },
                skin: None,
                cape: None,
                layers: SKIN_PARTS_ALL,
                local: false,
                armour: suit(i),
            };
            mesh.set_lamp([0.5, 0.6, 0.7]);
            mesh.set_ghost(i % 6 == 2);
            mesh.player_dressed(&player, Some(held), None);
            mesh.set_ghost(false);
            mesh.set_lamp([1.0; 3]);
        }
    }

    fn label(mesh: &mut EntityMesh, at: Vec3) {
        mesh.label(
            at,
            Vec3::X,
            Vec3::Y,
            12.0,
            [(b'a', 0.0), (b'b', 6.0)].into_iter(),
            false,
        );
    }

    /// The bytes of a layer's vertices, with boxes turned into vertices as the shader does it.
    fn layer_bytes(mesh: &EntityMesh, layer: usize) -> Vec<u8> {
        bytemuck::cast_slice(&mesh.flattened(layer)).to_vec()
    }

    fn assert_same(expected: &EntityMesh, actual: &EntityMesh) {
        for layer in 0..expected.batches.len() {
            let [a, b] = [expected, actual].map(|mesh| layer_bytes(mesh, layer));
            assert_eq!(a.len(), b.len(), "layer {layer}");
            let first = a.iter().zip(&b).position(|(a, b)| a != b);
            assert_eq!(first, None, "layer {layer} differs at this byte");
        }
    }

    #[test]
    fn a_crowd_built_fast_and_on_threads_matches_the_plain_way_vertex_for_vertex() {
        let model = model();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[0.5, 0.8, 0.3, 1.0]; 5],
        };
        let mobs = crowd(held);
        assert!(mobs.len() >= PARALLEL_FROM);
        for (threads, boxes) in [(1, false), (4, false), (1, true), (4, true)] {
            let mut plain = EntityMesh::reference(boxes);
            let mut fast = if boxes {
                EntityMesh::with_box_instances()
            } else {
                EntityMesh::default()
            };
            let mut builder = MobCrowd::with_threads(threads);
            // Twice, so scratch meshes left over from the last frame show up.
            for _ in 0..2 {
                for mesh in [&mut plain, &mut fast] {
                    mesh.clear();
                    mesh.set_origin(IVec3::new(16, 0, -16));
                    mesh.set_glint_tint([0.2, 0.4, 0.6]);
                    players(mesh, &held);
                }
                for (i, mob) in mobs.iter().enumerate() {
                    mob.draw(&mut plain);
                    if i % 50 == 0 {
                        label(&mut plain, mob.mob.position);
                    }
                }
                for mob in mobs.iter().step_by(50) {
                    label(&mut fast, mob.mob.position);
                }
                builder.draw(&mut fast, &mobs);
                // Whatever follows the crowd, a second crowd included, stays behind it.
                for mesh in [&mut plain, &mut fast] {
                    players(mesh, &held);
                }
                for mob in mobs.iter().take(100) {
                    mob.draw(&mut plain);
                }
                builder.draw(&mut fast, &mobs[..100]);
                // Mobs that hold nothing make runs long enough to stay records.
                let bare: Vec<MobDraw> = mobs.iter().map(|m| MobDraw::new(m.mob)).collect();
                for mob in &bare {
                    mob.draw(&mut plain);
                }
                builder.draw(&mut fast, &bare);
                assert_eq!(fast.holds_boxes(), boxes);
                assert_same(&plain, &fast);
                assert_eq!(plain.quad_count(), fast.quad_count());
                assert!(plain.quad_count() > 10_000);
                assert!(plain.batches.iter().filter(|b| !b.is_empty()).count() >= 5);
            }
            assert_eq!(builder.pool.get().is_some_and(Option::is_some), threads > 1);
        }
    }

    /// The quads of a layer in a fixed order: models are drawn grouped, not as they came.
    fn sorted_quads(mesh: &EntityMesh, layer: usize) -> Vec<Vec<u8>> {
        let bytes = layer_bytes(mesh, layer);
        let quad = 4 * std::mem::size_of::<crate::entities::EntityVertex>();
        let mut quads: Vec<_> = bytes.chunks(quad).map(<[u8]>::to_vec).collect();
        quads.sort_unstable();
        quads
    }

    #[test]
    fn items_drawn_from_records_match_the_plain_quads() {
        let model = model();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [16.0, 32.0],
            skull_skin: None,
            // Colours of whole bytes, as the client's are.
            tints: [[0.2, 0.4, 0.8, 1.0]; 5],
        };
        let mobs = crowd(held);
        for threads in [1, 4] {
            let mut plain = EntityMesh::reference(true);
            let mut fast = EntityMesh::with_box_instances();
            let mut builder = MobCrowd::with_threads(threads);
            for frame in 0..3 {
                for mesh in [&mut plain, &mut fast] {
                    mesh.clear();
                    mesh.set_glint_tint([0.2, 0.4, 0.6]);
                    players(mesh, &held);
                }
                for mob in &mobs {
                    mob.draw(&mut plain);
                }
                builder.draw(&mut fast, &mobs);
                assert_eq!(fast.held_records() > 0, frame > 0);
                assert_eq!(plain.quad_count(), fast.quad_count());
                for layer in 0..plain.batches.len() {
                    let [want, got] = [&plain, &fast].map(|mesh| sorted_quads(mesh, layer));
                    assert!(want == got, "layer {layer} in frame {frame}");
                }
            }
        }
    }

    fn hat() -> WornModel {
        const GEOMETRY: &str = r#"{"format_version":"1.12.0","minecraft:geometry":[{"description":{"identifier":"geometry.t","texture_width":32,"texture_height":32},"bones":[{"name":"hat","cubes":[{"origin":[-4,32,-4],"size":[8,2,8],"uv":[0,0]}]}]}]}"#;
        let model = CosmeticModel::parse(GEOMETRY.as_bytes(), Attach::Head, (32, 32)).unwrap();
        WornModel {
            model: Arc::new(model),
            texture: 1,
            over_armour: false,
            replaces_helmet: true,
            phase: 0.0,
        }
    }

    fn armed<'a>(held: HeldItem<'a>, count: usize) -> Vec<PlayerDraw<'a>> {
        (0..count)
            .map(|i| {
                let f = i as f32;
                let player = PlayerInstance {
                    position: Vec3::new(f, 64.0, f * -0.5),
                    body_yaw: f * 23.0,
                    pose: PlayerPose {
                        head_yaw: f * 31.0,
                        head_pitch: f % 40.0 - 20.0,
                        limb_swing: f,
                        limb_amount: 0.7,
                        swing: (i % 3) as f32 * 0.3,
                        sneaking: i % 4 == 1,
                        ..PlayerPose::default()
                    },
                    model: if i % 2 == 0 {
                        SkinModel::Classic
                    } else {
                        SkinModel::Slim
                    },
                    textured: i % 5 != 0,
                    hurt: i % 3 == 0,
                    death: if i % 17 == 7 { 0.5 } else { 0.0 },
                    skin: (i % 3 == 1).then_some((i % 2) as u16),
                    cape: (i % 6 == 4).then_some(Cape {
                        slot: if i % 12 == 4 { hd_cape_slot(2) } else { 3 },
                        shape: Default::default(),
                    }),
                    layers: SKIN_PARTS_ALL,
                    local: false,
                    armour: suit(i),
                };
                let enchanted = HeldItem {
                    enchanted: true,
                    ..held
                };
                PlayerDraw {
                    held: (i % 7 != 6).then_some(if i % 4 == 2 { enchanted } else { held }),
                    crown: (i % 11 == 3).then_some(HeadItem { held, skull: false }),
                    hat: (i % 5 == 2).then(hat),
                    bed: (i % 13 == 5).then_some([1.0, 0.0]),
                    arrows: (if i % 9 == 4 { 3 } else { 0 }, i as i32),
                    lamp: [0.4 + (i % 3) as f32 * 0.2, 0.7, 1.0].into(),
                    ghost: i % 10 == 8,
                    ..PlayerDraw::new(player)
                }
            })
            .collect()
    }

    fn skins() -> Arc<SkinMesh> {
        Arc::new(SkinMesh::new(
            SkinModel::Classic,
            &[MeshBox {
                part: PartKind::Head,
                min: [-4, -9, -4],
                size: [1, 1, 1],
                texel: [40, 8],
            }],
        ))
    }

    #[test]
    fn players_built_on_threads_match_the_plain_way_vertex_for_vertex() {
        let model = model();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[0.5, 0.8, 0.3, 1.0]; 5],
        };
        let players = armed(held, 120);
        let bare: Vec<PlayerDraw> = players.iter().map(|p| PlayerDraw::new(p.player)).collect();
        let mobs = crowd(held);
        assert!(players.len() >= PLAYERS_PARALLEL_FROM);
        for (threads, boxes) in [(4, false), (1, true), (4, true)] {
            let mut plain = EntityMesh::reference(boxes);
            let mut fast = if boxes {
                EntityMesh::with_box_instances()
            } else {
                EntityMesh::default()
            };
            let mut alone = EntityMesh::with_box_instances();
            let mut builder = MobCrowd::with_threads(threads);
            let mut single = MobCrowd::with_threads(1);
            for frame in 0..2 {
                for mesh in [&mut plain, &mut fast, &mut alone] {
                    mesh.clear();
                    mesh.set_origin(IVec3::new(16, 0, -16));
                    mesh.set_glint_tint([0.2, 0.4, 0.6]);
                    mesh.set_eye(Vec3::new(0.0, 65.0, 0.0));
                    mesh.set_old_look(true, true);
                    mesh.set_skin_mesh(1, [Some(skins()), None]);
                }
                for (i, player) in players.iter().enumerate() {
                    player.draw(&mut plain);
                    if i % 20 == 0 {
                        label(&mut plain, player.player.position);
                    }
                }
                for player in players.iter().step_by(20) {
                    label(&mut fast, player.player.position);
                    label(&mut alone, player.player.position);
                }
                builder.draw_players(&mut fast, &players);
                // Mobs follow the players in parts of their own, then players once more.
                for mob in &mobs {
                    mob.draw(&mut plain);
                }
                builder.draw(&mut fast, &mobs);
                for player in &bare {
                    player.draw(&mut plain);
                }
                builder.draw_players(&mut fast, &bare);
                single.draw_players(&mut alone, &players);
                single.draw(&mut alone, &mobs);
                single.draw_players(&mut alone, &bare);
                if boxes && frame > 0 {
                    // Skin layers and hats are records by now, drawn grouped.
                    assert!(fast.held_records() > 0);
                    assert_eq!(fast.held_records(), alone.held_records());
                    for layer in 0..fast.batches.len() {
                        let [want, got] = [&alone, &fast].map(|mesh| sorted_quads(mesh, layer));
                        assert!(want == got, "layer {layer}");
                    }
                } else {
                    assert_same(&plain, &fast);
                }
                assert_eq!(plain.quad_count(), fast.quad_count());
                assert!(plain.uses_hd_cape(2) && fast.uses_hd_cape(2));
                assert!(!fast.uses_hd_cape(1));
            }
        }
    }

    #[test]
    fn a_few_players_start_no_threads() {
        let mut builder = MobCrowd::with_threads(4);
        let model = model();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut mesh = EntityMesh::default();
        builder.draw_players(&mut mesh, &armed(held, PLAYERS_PARALLEL_FROM - 1));
        assert!(!mesh.is_empty());
        assert!(builder.pool.get().is_none());
    }

    #[test]
    fn the_player_list_of_a_frame_keeps_its_memory_for_the_next() {
        let mut builder = MobCrowd::with_threads(1);
        let mut list = builder.player_list();
        list.reserve(100);
        let (at, capacity) = (list.as_ptr().addr(), list.capacity());
        builder.recycle_players(list);
        let next = builder.player_list();
        assert_eq!((next.as_ptr().addr(), next.capacity()), (at, capacity));
    }

    #[test]
    fn the_list_of_a_frame_keeps_its_memory_for_the_next() {
        let mut builder = MobCrowd::with_threads(1);
        let mut list = builder.list();
        list.reserve(100);
        let (at, capacity) = (list.as_ptr().addr(), list.capacity());
        builder.recycle(list);
        let next = builder.list();
        assert_eq!((next.as_ptr().addr(), next.capacity()), (at, capacity));
    }

    #[test]
    fn a_small_crowd_starts_no_threads() {
        let mut builder = MobCrowd::with_threads(4);
        let mobs = vec![
            MobDraw::new(MobInstance::new(
                MobKind::Pig,
                MobLook::default(),
                Vec3::ZERO
            ));
            PARALLEL_FROM - 1
        ];
        let mut mesh = EntityMesh::default();
        builder.draw(&mut mesh, &mobs);
        assert!(!mesh.is_empty());
        assert!(builder.pool.get().is_none());
    }
}
