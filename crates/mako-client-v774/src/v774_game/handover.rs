//! The renderer comes from the 1.8.9 program, whose mods have set it up for themselves.

use mako_assets::BlockAtlas;
use mako_render::{RenderError, Renderer};

/// Makes the renderer of the title screen that of a 1.21.11 game with these block textures.
pub fn take_over(
    renderer: &mut Renderer,
    tiles: Vec<[f32; 4]>,
    atlas: &BlockAtlas,
) -> Result<(), RenderError> {
    renderer.leave_game();
    // The 1.21.11 tile table first, so the atlas swap does not build
    // (and warn about) a 1.8.9 table that is replaced right away.
    renderer.world_mut().set_tile_table(tiles);
    let taken = renderer.set_block_atlas(atlas);
    if taken.is_err() {
        // It goes back to 1.8.9, which has other tiles.
        renderer.leave_game();
    } else {
        renderer.drop_far_palette();
        renderer.free_classic_tiles();
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renderer() -> Renderer {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions {
                    enable: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let atlas = mako_render::checker_atlas();
        pollster::block_on(Renderer::offscreen(&instance, (64, 64), &atlas)).unwrap()
    }

    /// The light of a cave, of a night and of noon.
    fn light(renderer: &Renderer) -> [[f32; 3]; 3] {
        let lighting = renderer.world().lighting();
        [(0, 0), (4, 0), (15, 0)].map(|(sky, block)| lighting.light(sky, block))
    }

    /// What the 1.8.9 program does in every frame with the Fullbright mod on, and what it did when
    /// it joined a Nether.
    fn frame_of_189(renderer: &mut Renderer) {
        renderer.set_fullbright(1.0);
        renderer.set_ambient_light(0.1);
        renderer.set_eye_in_solid(true);
    }

    #[test]
    fn no_mod_of_189_lights_a_1_21_11_world() {
        let atlas = mako_render::checker_atlas();
        let plain = light(&renderer());
        let mut handed_over = renderer();
        frame_of_189(&mut handed_over);
        let modded = light(&handed_over);
        assert!(modded[0][0] > 0.9 && plain[0][0] < 0.1);
        take_over(&mut handed_over, vec![[0.0; 4]], &atlas).unwrap();
        assert_eq!(light(&handed_over), plain);
        frame_of_189(&mut handed_over);
        assert_eq!(light(&handed_over), modded, "1.8.9 has its own light again");
    }

    #[test]
    fn a_failed_start_leaves_no_tiles_of_1_21_11() {
        let mut broken = mako_render::checker_atlas();
        broken.image.rgba.pop();
        let mut renderer = renderer();
        assert!(take_over(&mut renderer, vec![[0.0; 4]], &broken).is_err());
        assert!(!renderer.world().has_tile_table());
    }
}
