use std::sync::Mutex;
use std::time::{Duration, Instant};

use glam::{DVec3, IVec3, Vec3};
use mako_assets::{
    BlockAtlas, MinecraftDir, TileSheet, UnicodeFont, banner_slot_origin, tile_banner_rect,
};
use mako_render::camera::Camera;
use mako_render::tile_mesh::spawner_transform;
use mako_render::{
    EntityMesh, GlowMesh, GlowMoment, MobInstance, Renderer, StaticMesh, TileBuilder, TileVertex,
    mob_kind,
};
use mako_world::{SkullOwner, TileData, World};

use crate::banner_tex::{BannerSlots, BannerSpec, WorldBanners};
use mako_client_survival::table_books::TableBooks;
pub use mako_client_survival::table_books::nearest_reader;

const REBUILD_INTERVAL: Duration = Duration::from_millis(250);
const MOVE_REBUILD: f32 = 32.0;
const BEACON_INTERVAL: Duration = Duration::from_secs(4);
const MODEL_RANGE: f32 = 64.0;
/// How far before the eye the client looks into a portal from.
const PORTAL_VIEW: f32 = 0.05;

pub struct TileView {
    started: Instant,
    builder: Option<TileBuilder>,
    mesh: StaticMesh,
    dynamic: Vec<TileVertex>,
    glow: GlowMesh,
    version: Option<(u64, usize)>,
    font: Option<(u32, bool)>,
    built_at: Option<(Instant, [f32; 3])>,
    drew_dynamic: bool,
    banners: WorldBanners,
    books: TableBooks,
}

impl Default for TileView {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            builder: None,
            mesh: StaticMesh::default(),
            dynamic: Vec::new(),
            glow: GlowMesh::default(),
            version: None,
            font: None,
            built_at: None,
            drew_dynamic: false,
            banners: WorldBanners::default(),
            books: TableBooks::default(),
        }
    }
}

fn needs_rebuild(
    built: Option<(Instant, [f32; 3])>,
    changed: bool,
    now: Instant,
    eye: [f32; 3],
) -> bool {
    let Some((at, center)) = built else {
        return true;
    };
    if now.duration_since(at) < REBUILD_INTERVAL {
        return false;
    }
    let dx = eye[0] - center[0];
    let dz = eye[2] - center[2];
    changed || dx * dx + dz * dz >= MOVE_REBUILD * MOVE_REBUILD
}

fn near(at: [i32; 3], eye: [f32; 3]) -> bool {
    let dx = at[0] as f32 + 0.5 - eye[0];
    let dy = at[1] as f32 + 0.5 - eye[1];
    let dz = at[2] as f32 + 0.5 - eye[2];
    dx * dx + dy * dy + dz * dz <= MODEL_RANGE * MODEL_RANGE
}

/// The tile entity textures of the plain 1.8.9 jar, without resource packs.
pub fn load_sheet(atlas: &BlockAtlas) -> Option<TileSheet> {
    let load = || -> anyhow::Result<_> {
        Ok(MinecraftDir::locate()?
            .version("1.8.9")?
            .tile_sheet(Some(atlas))?)
    };
    load()
        .map_err(|error| {
            log::warn!("cannot load tile entity textures, they are not drawn: {error}");
        })
        .ok()
}

impl TileView {
    pub fn load(atlas: &BlockAtlas, renderer: &Renderer) -> Self {
        Self::new(load_sheet(atlas), renderer)
    }

    pub fn new(sheet: Option<TileSheet>, renderer: &Renderer) -> Self {
        let Some(sheet) = sheet else {
            return Self::default();
        };
        if !renderer.set_tile_sheet(&sheet.image) {
            log::warn!("cannot upload the tile entity textures");
            return Self::default();
        }
        Self {
            builder: Some(TileBuilder::new(sheet)),
            ..Self::default()
        }
    }

    pub fn pump_banners(&self, slots: &Mutex<BannerSlots>, renderer: &Renderer) {
        let Some(builder) = &self.builder else {
            return;
        };
        let Ok(mut slots) = slots.lock() else {
            return;
        };
        for (key, spec) in slots.take_pending() {
            let slot = slots.claim(key);
            let uploaded = banner_slot_origin(slot)
                .zip(spec.compose(builder.sheet()))
                .is_some_and(|((x, y), image)| renderer.set_gui_region(x, y, &image));
            slots.finish(key, slot, uploaded);
        }
    }

    /// `origin` is the render origin: a rebuilt static mesh (and the dynamic
    /// one drawn with it) is relative to it.
    pub fn sync(
        &mut self,
        world: &World,
        renderer: &mut Renderer,
        partial: f32,
        (camera, origin): (&Camera, IVec3),
        unicode: Option<&UnicodeFont>,
    ) {
        let Some(builder) = &self.builder else {
            return;
        };
        let eye = camera.position.to_array();
        let elapsed = self.started.elapsed();
        let ticks = elapsed.as_secs_f32() * 20.0;
        let version = (world.tiles.version(), world.tiles.len());
        // Sign text follows the unicode font and the forced-unicode option, so a change of either rebuilds it.
        let font = unicode.map(|u| (u.id(), u.forced()));
        let now = Instant::now();
        let beacon_due = self.mesh.beacons > 0
            && self
                .built_at
                .is_some_and(|(at, _)| now.duration_since(at) >= BEACON_INTERVAL);
        if needs_rebuild(
            self.built_at,
            self.version != Some(version) || self.font != font || beacon_due,
            now,
            eye,
        ) {
            let banners = &mut self.banners;
            banners.begin();
            let renderer_ref = &*renderer;
            builder.build_static(
                world,
                &mut self.mesh,
                (eye, origin),
                (unicode, |rect, image| {
                    renderer_ref.set_tile_region(rect, image)
                }),
                |base, patterns| {
                    let spec = BannerSpec::placed(base, patterns);
                    banners.slot(spec.key(), |slot| {
                        tile_banner_rect(slot)
                            .zip(spec.compose(builder.sheet()))
                            .is_some_and(|(rect, image)| renderer_ref.set_tile_region(rect, &image))
                    })
                },
            );
            self.font = font;
            renderer.set_tiles_static(&self.mesh.opaque, self.mesh.origin);
            self.version = Some(version);
            self.built_at = Some((now, eye));
        }
        let animated = world.tiles.animating_count() > 0 || !self.mesh.banners.is_empty();
        if animated {
            builder.build_dynamic(world, &self.mesh, partial, ticks, eye, &mut self.dynamic);
            renderer.set_tiles_dynamic(&self.dynamic);
        } else if self.drew_dynamic {
            self.dynamic.clear();
            renderer.set_tiles_dynamic(&self.dynamic);
        }
        self.drew_dynamic = animated;
        let glowed = !self.glow.is_empty();
        let shown = (&self.mesh.beams[..], &self.mesh.portals[..]);
        if glowed || !shown.0.is_empty() || !shown.1.is_empty() {
            let moment = GlowMoment {
                ticks: elapsed.as_secs_f64() * 20.0,
                millis: elapsed.as_millis() as u64,
                eye: DVec3::from(camera.position + camera.forward() * PORTAL_VIEW),
            };
            self.glow
                .build(builder.sheet(), shown, self.mesh.origin, &moment);
            renderer.set_tiles_glow(&self.glow);
        }
    }

    pub fn animate_books(&mut self, now: Instant, reader: impl Fn([f32; 3]) -> Option<[f32; 3]>) {
        self.books.update(now, &self.mesh.books, reader);
    }

    pub fn push_models(
        &self,
        mesh: &mut EntityMesh,
        (world, partial): (&World, f32),
        eye: [f32; 3],
        mobs: bool,
        skin: impl Fn(&SkullOwner) -> Option<u16>,
        lamp: impl Fn(Vec3) -> [f32; 3],
    ) {
        if self.builder.is_none() {
            return;
        }
        let shown = |at: &[i32; 3]| mobs && near(*at, eye);
        // Model positions are relative to the entity mesh's origin; the lamp
        // still looks up absolute positions.
        let origin = mesh.origin();
        let placed = |at: [i32; 3]| (IVec3::from_array(at) - origin).as_vec3();
        for &at in self.mesh.books.iter().filter(|at| shown(at)) {
            let Some((yaw, pose)) = self.books.pose(at) else {
                continue;
            };
            let table = Vec3::new(at[0] as f32, at[1] as f32, at[2] as f32);
            mesh.set_lamp(lamp(table + Vec3::new(0.5, 0.9, 0.5)));
            mesh.table_book(placed(at), yaw, &pose);
        }
        mesh.set_lamp([1.0; 3]);
        for &(at, id) in self.mesh.spawners.iter().filter(|(at, _)| shown(at)) {
            let Some(kind) = mob_kind(id) else {
                continue;
            };
            let centre = Vec3::new(at[0] as f32 + 0.5, at[1] as f32 + 0.5, at[2] as f32 + 0.5);
            let mob = MobInstance::caged(kind, lamp(centre), partial);
            let place = (IVec3::from_array(at) - origin).to_array();
            mesh.spawner_mob(
                &mob,
                spawner_transform(place, world.tiles.spin(at).degrees(partial)),
            );
        }
        for (at, matrix) in self.mesh.heads.iter().filter(|(at, _)| near(*at, eye)) {
            let texture = match world.tiles.get(*at).map(|tile| &tile.data) {
                Some(TileData::Skull {
                    owner: Some(owner), ..
                }) => skin(owner),
                _ => None,
            };
            let centre = Vec3::new(at[0] as f32 + 0.5, at[1] as f32 + 0.5, at[2] as f32 + 0.5);
            mesh.set_lamp(lamp(centre));
            // Head matrices are relative to the static mesh's origin.
            let shift = (self.mesh.origin - origin).as_vec3();
            mesh.skull_head(glam::Mat4::from_translation(shift) * *matrix, texture);
        }
        mesh.set_lamp([1.0; 3]);
    }
}

#[cfg(test)]
mod tests;
