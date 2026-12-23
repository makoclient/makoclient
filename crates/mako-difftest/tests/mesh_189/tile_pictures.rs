//! Blocks with a renderer of their own against the pictures of the real client.

use glam::{IVec3, Vec3};
use mako_assets::{MinecraftDir, TileSheet, UnicodeFont, tile_banner_rect};
use mako_client_base::banner_tex::BannerSpec;
use mako_render::tile_mesh::spawner_transform;
use mako_render::tiles::TileRenderer;
use mako_render::{
    BookPose, GlowMesh, GlowMoment, MobInstance, StaticMesh, TileBuilder, block_models, mob_kind,
};

use crate::judge::Gallery;
use crate::pixels::View;
use crate::render::{COLOR, DEPTH, Shot, Stage};
use crate::studio::Studio;
use crate::tile_cases::{self, TileCase};
use crate::{Result, VERSION, traces};

/// The time that `Easel.java` stops the client at.
const MILLIS: u64 = 1234;
const NEAR: f64 = 0.05;

struct TileStudio {
    stage: Stage,
    builder: TileBuilder,
    renderer: TileRenderer,
    unicode: Option<UnicodeFont>,
    models: Studio,
}

impl TileStudio {
    fn new(sheet: TileSheet, models: Studio) -> Result<Self> {
        let stage = Stage::new()?;
        let renderer = TileRenderer::new(&stage.device, &stage.uniforms, COLOR, DEPTH);
        let whole = mako_assets::SheetRect {
            x: 0,
            y: 0,
            width: sheet.image.width,
            height: sheet.image.height,
        };
        assert!(renderer.set_region(&stage.queue, whole, &sheet.image));
        Ok(Self {
            stage,
            builder: TileBuilder::new(sheet),
            renderer,
            unicode: UnicodeFont::open(Vec::new()),
            models,
        })
    }

    fn draw(&mut self, case: &TileCase, view: &View) -> Result<Vec<[u8; 3]>> {
        let shot = Shot::of(view);
        let eye = (shot.eye + shot.origin.as_vec3()).to_array();
        let (renderer, queue) = (&mut self.renderer, &self.stage.queue);
        let (mut mesh, mut moving) = (StaticMesh::default(), Vec::new());
        let sheet = self.builder.sheet();
        self.builder.build_static(
            &case.world,
            &mut mesh,
            (eye, shot.origin),
            (self.unicode.as_ref(), |rect, image| {
                renderer.set_region(queue, rect, image)
            }),
            |base, patterns| {
                let image = BannerSpec::placed(base, patterns).compose(sheet)?;
                renderer
                    .set_region(queue, tile_banner_rect(0)?, &image)
                    .then_some(0)
            },
        );
        if !mesh.books.is_empty() || !mesh.spawners.is_empty() {
            return self.draw_model(case, view, &mesh);
        }
        self.builder.build_dynamic(
            &case.world,
            &mesh,
            1.0,
            (case.time % 100) as f32,
            eye,
            &mut moving,
        );
        let device = &self.stage.device;
        renderer.upload_static(device, queue, &mesh.opaque, mesh.origin);
        let ahead = view.model_view.inverse().transform_vector3(Vec3::NEG_Z);
        let mut glow = GlowMesh::default();
        glow.build(
            self.builder.sheet(),
            (&mesh.beams, &mesh.portals),
            mesh.origin,
            &GlowMoment {
                ticks: case.time as f64,
                millis: MILLIS,
                eye: shot.eye.as_dvec3() + shot.origin.as_dvec3() + ahead.as_dvec3() * NEAR,
            },
        );
        renderer.upload_glow(device, queue, &glow);
        renderer.upload_dynamic(device, queue, &moving);
        renderer.set_fog(queue, &shot.fog);
        self.stage.uniforms.set_origin(shot.origin);
        let light = &view.light.inputs;
        renderer.prepare(
            &mut self.stage.uniforms,
            &shot.view_proj,
            [light.sun, light.gamma, light.ambient, 0.0],
            [0.0, 0.0, light.flicker, 0.0],
        );
        self.stage.uniforms.flush(queue);
        self.stage.picture(view, |pass| self.renderer.draw(pass))
    }

    fn draw_model(
        &mut self,
        case: &TileCase,
        view: &View,
        tiles: &StaticMesh,
    ) -> Result<Vec<[u8; 3]>> {
        let [sky, block] = case.light;
        let lamp = view.light.inputs.light(sky, block);
        self.models.draw(view, |mesh, _, shot| {
            let placed = |at: [i32; 3]| IVec3::from_array(at) - shot.origin;
            if let ([at, ..], &[ticks, yaw, flip, open]) = (&tiles.books[..], &case.pose[..]) {
                mesh.set_lamp(lamp);
                mesh.table_book(
                    placed(*at).as_vec3(),
                    yaw,
                    &BookPose::new(open, flip, ticks),
                );
            }
            if let ([(at, id), ..], &[degrees]) = (&tiles.spawners[..], &case.pose[..])
                && let Some(kind) = mob_kind(*id)
            {
                let mob = MobInstance::caged(kind, lamp, 0.0);
                mesh.spawner_mob(&mob, spawner_transform(placed(*at).to_array(), degrees));
            }
        })
    }
}

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn tile_entities_match_the_real_client() -> Result {
    let cases = tile_cases::read(&traces().join("block-mesh-189.bin.gz.tiles.gz"))?;
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    let atlas = jar.block_atlas()?;
    block_models::install_from_jar(&mut jar);
    let models = Studio::new(&mut jar)?;
    let mut studio = TileStudio::new(jar.tile_sheet(Some(&atlas))?, models)?;
    let mut gallery = Gallery::new("tile-pixels-189")?;
    for case in &cases {
        for view in &case.views {
            if gallery.wants(view) {
                gallery.show(view, &studio.draw(case, view)?)?;
            }
        }
    }
    gallery.close()
}
