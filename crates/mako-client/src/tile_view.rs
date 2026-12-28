use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glam::{IVec3, Vec3};
use mako_assets::{
    BlockAtlas, Image, MinecraftDir, SheetRect, TileSheet, UnicodeFont, banner_slot_origin,
    tile_banner_rect,
};
use mako_render::tile_mesh::spawner_transform;
use mako_render::{
    EntityMesh, MobInstance, MobLook, OriginFrustum, Renderer, TileBuilder, TileMesher, TileVertex,
    mob_kind,
};
use mako_world::{SkullOwner, TileData, World};

use crate::banner_tex::{BannerSlots, BannerSpec, WorldBanners};
use mako_client_survival::table_books::TableBooks;
pub use mako_client_survival::table_books::nearest_reader;

const REBUILD_INTERVAL: Duration = Duration::from_millis(100);
const MOVE_REBUILD: f32 = 32.0;
const BEACON_INTERVAL: Duration = Duration::from_secs(4);
const MODEL_RANGE: f32 = 64.0;
const MODEL_CULL: f32 = 2.5;

pub struct TileView {
    started: Instant,
    mesher: Option<TileMesher>,
    dynamic: Vec<TileVertex>,
    version: Option<(u64, usize)>,
    font: Option<(u32, bool)>,
    built_at: Option<(Instant, [f32; 3])>,
    drew_dynamic: bool,
    /// Whether a shader pack wants normals with the meshes.
    normals: bool,
    banners: WorldBanners,
    /// Banner pictures for the mesh under way. The mesh on the screen may still use their slots.
    staged: Vec<(SheetRect, Image)>,
    books: TableBooks,
}

impl Default for TileView {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            mesher: None,
            dynamic: Vec::new(),
            version: None,
            font: None,
            built_at: None,
            drew_dynamic: false,
            normals: false,
            banners: WorldBanners::default(),
            staged: Vec::new(),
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
            mesher: Some(TileMesher::new(TileBuilder::new(sheet))),
            ..Self::default()
        }
    }

    /// Has the mesh ready when `sync` returns, for a single picture.
    pub fn build_at_once(&mut self) {
        if let Some(mesher) = &mut self.mesher {
            mesher.build_at_once();
        }
    }

    pub fn pump_banners(&self, slots: &Mutex<BannerSlots>, renderer: &Renderer) {
        let Some(mesher) = &self.mesher else {
            return;
        };
        let Ok(mut slots) = slots.lock() else {
            return;
        };
        for (key, spec) in slots.take_pending() {
            let slot = slots.claim(key);
            let uploaded = banner_slot_origin(slot)
                .zip(spec.compose(mesher.builder().sheet()))
                .is_some_and(|((x, y), image)| renderer.set_gui_region(x, y, &image));
            slots.finish(key, slot, uploaded);
        }
    }

    /// `origin` is the render origin: a rebuilt static mesh (and the dynamic
    /// one drawn with it) is relative to it or to a place near it. Banners and
    /// open chests outside `view` are left out of the dynamic mesh.
    pub fn sync(
        &mut self,
        world: &World,
        renderer: &mut Renderer,
        partial: f32,
        (eye, origin): ([f32; 3], IVec3),
        unicode: Option<&Arc<UnicodeFont>>,
        view: Option<&OriginFrustum>,
    ) {
        let Some(mesher) = &mut self.mesher else {
            return;
        };
        let ticks = self.started.elapsed().as_secs_f32() * 20.0;
        let version = (world.tiles.version(), world.tiles.len());
        // Sign text follows the unicode font and the forced-unicode option, so a change of either rebuilds it.
        let font = unicode.map(|u| (u.id(), u.forced()));
        let now = Instant::now();
        let beacon_due = mesher.mesh().beacons > 0
            && self
                .built_at
                .is_some_and(|(at, _)| now.duration_since(at) >= BEACON_INTERVAL);
        let changed = self.version != Some(version) || self.font != font || beacon_due;
        // A pack that starts to run needs the mesh uploaded again, with normals.
        if self.normals != renderer.needs_tile_normals() {
            self.normals = !self.normals;
            (self.version, self.built_at) = (None, None);
        }
        if mesher.ready(now) && needs_rebuild(self.built_at, changed, now, eye) {
            let banners = &mut self.banners;
            let staged = &mut self.staged;
            let builder = Arc::clone(mesher.builder());
            banners.begin();
            mesher.start(world, (eye, origin), unicode, |base, patterns| {
                let spec = BannerSpec::placed(base, patterns);
                banners.slot(spec.key(), |slot| {
                    let picture = tile_banner_rect(slot).zip(spec.compose(builder.sheet()));
                    let found = picture.is_some();
                    staged.extend(picture);
                    found
                })
            });
            self.font = font;
            self.version = Some(version);
            self.built_at = Some((now, eye));
        }
        if mesher.finish(|rect, image| renderer.set_tile_region(rect, image)) {
            for (rect, image) in self.staged.drain(..) {
                renderer.set_tile_region(rect, &image);
            }
            renderer.set_tile_mesh(mesher.mesh());
        }
        let mesh = mesher.mesh();
        let animated = mesh.has_moving(world);
        if animated {
            mesher.builder().build_dynamic_in(
                world,
                mesh,
                (partial, ticks),
                (eye, view),
                &mut self.dynamic,
            );
            renderer.set_tiles_dynamic(&self.dynamic);
        } else if self.drew_dynamic {
            self.dynamic.clear();
            renderer.set_tiles_dynamic(&self.dynamic);
        }
        self.drew_dynamic = animated;
    }

    pub fn animate_books(&mut self, now: Instant, reader: impl Fn([f32; 3]) -> Option<[f32; 3]>) {
        let places = self.mesher.as_ref().map(|mesher| &mesher.mesh().books[..]);
        self.books.update(now, places.unwrap_or_default(), reader);
    }

    pub fn push_models(
        &self,
        mesh: &mut EntityMesh,
        world: &World,
        eye: [f32; 3],
        mobs: bool,
        skin: impl Fn(&SkullOwner) -> Option<u16>,
        lamp: impl Fn(Vec3) -> mako_render::Lamp,
    ) {
        self.push_models_in_view(mesh, world, eye, mobs, |_, _, _| true, skin, lamp);
    }

    /// `push_models` without the books and heads that `visible` (block, and the corners of its
    /// model around it) rules out.
    #[allow(clippy::too_many_arguments)]
    pub fn push_models_in_view(
        &self,
        mesh: &mut EntityMesh,
        world: &World,
        eye: [f32; 3],
        mobs: bool,
        visible: impl Fn([i32; 3], Vec3, Vec3) -> bool,
        skin: impl Fn(&SkullOwner) -> Option<u16>,
        lamp: impl Fn(Vec3) -> mako_render::Lamp,
    ) {
        let Some(mesher) = &self.mesher else {
            return;
        };
        let tiles = mesher.mesh();
        let shown = |at: &[i32; 3]| mobs && near(*at, eye);
        let in_view = |at: [i32; 3]| visible(at, Vec3::splat(-MODEL_CULL), Vec3::splat(MODEL_CULL));
        // Model positions are relative to the entity mesh's origin; the lamp
        // still looks up absolute positions.
        let origin = mesh.origin();
        let placed = |at: [i32; 3]| (IVec3::from_array(at) - origin).as_vec3();
        for &at in tiles.books.iter().filter(|&&at| shown(&at) && in_view(at)) {
            let Some((yaw, pose)) = self.books.pose(at) else {
                continue;
            };
            let table = Vec3::new(at[0] as f32, at[1] as f32, at[2] as f32);
            mesh.set_lamp(lamp(table + Vec3::new(0.5, 0.9, 0.5)));
            mesh.table_book(placed(at), yaw, &pose);
        }
        mesh.set_lamp([1.0; 3]);
        let time = self.books.ticks();
        for &(at, id) in tiles.spawners.iter().filter(|(at, _)| shown(at)) {
            let Some(kind) = mob_kind(id) else {
                continue;
            };
            let centre = Vec3::new(at[0] as f32 + 0.5, at[1] as f32 + 0.5, at[2] as f32 + 0.5);
            let mut mob = MobInstance::new(kind, MobLook::default(), Vec3::ZERO);
            mob.age = time;
            mob.light = lamp(centre);
            let place = (IVec3::from_array(at) - origin).to_array();
            mesh.spawner_mob(&mob, spawner_transform(place, id, time));
        }
        for (at, matrix) in tiles.heads.iter().filter(|(at, _)| near(*at, eye)) {
            let texture = match world.tiles.get(*at).map(|tile| &tile.data) {
                Some(TileData::Skull {
                    owner: Some(owner), ..
                }) => skin(owner),
                _ => None,
            };
            // Only now: the skin keeps its texture while the head is near.
            if !in_view(*at) {
                continue;
            }
            let centre = Vec3::new(at[0] as f32 + 0.5, at[1] as f32 + 0.5, at[2] as f32 + 0.5);
            mesh.set_lamp(lamp(centre));
            // Head matrices are relative to the static mesh's origin.
            let shift = (tiles.origin - origin).as_vec3();
            mesh.skull_head(glam::Mat4::from_translation(shift) * *matrix, texture);
        }
        mesh.set_lamp([1.0; 3]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuilds_are_throttled_and_follow_the_camera() {
        let start = Instant::now();
        let eye = [0.0, 64.0, 0.0];
        assert!(needs_rebuild(None, false, start, eye));
        let built = Some((start, eye));
        let soon = start + Duration::from_millis(50);
        assert!(!needs_rebuild(built, true, soon, eye));
        let later = start + Duration::from_millis(300);
        assert!(needs_rebuild(built, true, later, eye));
        assert!(!needs_rebuild(built, false, later, [5.0, 64.0, 5.0]));
        assert!(needs_rebuild(built, false, later, [40.0, 64.0, 0.0]));
    }

    #[test]
    fn the_nearest_reader_within_reach_is_chosen() {
        let centre = [0.5, 64.5, 0.5];
        let readers = [[2.5, 64.5, 0.5], [1.5, 64.5, 0.5], [0.5, 64.5, 10.0]];
        assert_eq!(nearest_reader(centre, readers), Some([1.5, 64.5, 0.5]));
        assert_eq!(nearest_reader(centre, [[0.5, 64.5, 10.0]]), None);
        assert_eq!(nearest_reader(centre, []), None);
    }

    #[test]
    fn models_are_only_pushed_close_to_the_camera() {
        assert!(near([0, 64, 0], [0.5, 64.5, 0.5]));
        assert!(!near([0, 64, 0], [0.5, 64.5, MODEL_RANGE + 2.0]));
    }
}
