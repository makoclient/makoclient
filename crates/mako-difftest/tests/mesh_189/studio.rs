//! Draws entities the way the game does, for a comparison with a recorded picture.

use mako_assets::{Image, VersionJar};
use mako_client_base::items::ItemIcons;
use mako_render::entities::{EntityMesh, EntityRenderer};
use mako_render::frame_arena::FrameArena;

use crate::Result;
use crate::map_card;
use crate::pixels::View;
use crate::render::{COLOR, DEPTH, Shot, Stage};

/// The time that `Easel.java` stops the client at.
pub const GLINT_SECONDS: f32 = 1.234;

/// The light at sky and block light in sixteenths of a level, between which the client blends.
pub fn lamp(view: &View, [sky, block]: [i32; 2]) -> [f32; 3] {
    let at = |block: i32| {
        view.light
            .inputs
            .light((sky / 16) as u8, block.min(15) as u8)
    };
    let (low, high) = (at(block / 16), at(block / 16 + 1));
    let part = (block % 16) as f32 / 16.0;
    std::array::from_fn(|i| low[i] + (high[i] - low[i]) * part)
}

pub struct Studio {
    stage: Stage,
    pub renderer: EntityRenderer,
    arena: FrameArena,
    pub icons: ItemIcons,
}

impl Studio {
    pub fn new(jar: &mut VersionJar) -> Result<Self> {
        let stage = Stage::new()?;
        let mut renderer = EntityRenderer::new(&stage.device, &stage.uniforms, COLOR, DEPTH);
        let mut gui = jar.gui_atlas()?;
        let mut models = jar.item_models(&gui.icons, &gui.image.rgba, gui.image.width);
        jar.tile_item_models(&mut gui.image.rgba, &mut models);
        let queue = &stage.queue;
        renderer.set_mob_textures(queue, &jar.mob_textures());
        let (steve, alex) = jar.default_skins()?;
        renderer.set_skins(queue, &steve, &alex);
        renderer.set_armour(queue, &jar.armour_textures());
        renderer.set_font(queue, &gui.image.rgba);
        renderer.set_glint(queue, &jar.glint_texture().ok_or("no glint texture")?);
        renderer.set_glint_time(GLINT_SECONDS);
        let [background, icons, border] = jar.map_art().ok_or("no map textures")?;
        renderer.set_map_art(queue, &background, &icons, &border);
        renderer.set_map(queue, 0, &map_card::card().0);
        Ok(Self {
            arena: FrameArena::new(&stage.device),
            icons: ItemIcons::new(models, &gui),
            renderer,
            stage,
        })
    }

    /// Skins and capes have the same slots.
    pub fn set_skin(&self, slot: u16, image: &Image) {
        self.renderer.set_slot(&self.stage.queue, slot, image);
    }

    pub fn draw(
        &mut self,
        view: &View,
        fill: impl FnOnce(&mut EntityMesh, &ItemIcons, &Shot),
    ) -> Result<Vec<[u8; 3]>> {
        let shot = Shot::of(view);
        let mut mesh = EntityMesh::default();
        mesh.set_origin(shot.origin);
        mesh.set_eye(shot.eye);
        // The recorder is a spectator.
        mesh.set_sees_invisible(true);
        fill(&mut mesh, &self.icons, &shot);
        let Stage {
            device,
            queue,
            uniforms,
            ..
        } = &mut self.stage;
        uniforms.set_origin(shot.origin);
        self.renderer.set_fog(queue, &shot.fog);
        self.renderer.prepare(
            device,
            queue,
            uniforms,
            &mut self.arena,
            &shot.view_proj,
            &mesh,
        );
        uniforms.flush(queue);
        self.arena.flush(device, queue);
        self.stage.picture(view, |pass| self.renderer.draw(pass))
    }
}
