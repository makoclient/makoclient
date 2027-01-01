//! The renderer changes hands: a 1.21.11 game takes it over from the title screen, where the 1.8.9
//! program and its mods have set it up, and gives it back.

use glam::Mat4;

use super::{Renderer, VANILLA_HIT_COLOUR};
use crate::blur::BlurLook;
use crate::clouds::Weather;
use crate::daylight::{SkyState, VANILLA_HURT_FLASH, WeatherView};
use crate::first_person::Bobbing;
use crate::outline::OutlineStyle;
use crate::screen_overlay::OverlayView;

impl Renderer {
    /// Takes back what a game and its mods have set. What stays are the options and the textures,
    /// which whoever comes next sets again.
    ///
    /// Called in both directions: 1.8.9's Fullbright would light a 1.21.11 world, which has no such
    /// mod, and 1.21.11's Darkness would dim a world of 1.8.9.
    ///
    /// Every field is named, so that a new one does not compile until somebody has decided here
    /// whether it may outlive the game.
    pub fn leave_game(&mut self) {
        self.set_interface_pictures(&[]);
        self.set_song_cover(None);
        let Self {
            world,
            ui,
            blur_background,
            blur_look,
            entities,
            entities_v774,
            hand_v774,
            gui_v774,
            gui_v774_at,
            gui_v774_window,
            gui_entities,
            hand_entities,
            outline_target,
            outline_shape,
            outline_blended,
            water_overlay,
            screen_overlay,
            clouds,
            cloud_ticks,
            cloud_weather,
            starfield_ticks,
            starfield_backdrop,
            end_sky,
            flash_now,
            border_now,
            view_bob,
            view_roll,
            view_warp,
            hand_fov_scale,
            hand_offset,
            motion_weight,
            sky_preview,
            hit_colour,
            panorama_active,
            panorama_plain,
            panorama_time,
            particle_batch,
            crack_list,
            face_crack_list,
            behind_glass,
            sky_words,
            fixed_seconds,
            sky_state: _,
            weather: _,
            surface: _,
            starfield: _,
            end_flash: _,
            border: _,
            glow_outline: _,
            still,
            device: _,
            queue: _,
            config: _,
            ui_renderer: _,
            blur_regions: _,
            background_blur: _,
            blur_pipelines: _,
            motion_blur: _,
            boxes: _,
            box_renderer: _,
            hd_capes: _,
            entity_renderer: _,
            entities_v774_renderer: _,
            outline: _,
            outline_block: _,
            outline_contrast: _,
            sky: _,
            weather_renderer: _,
            cloud_settings: _,
            particles: _,
            shadows: _,
            shadow_renderer: _,
            entity_shadows: _,
            view_bobbing: _,
            panorama: _,
            cracks: _,
            tiles: _,
            lod: _,
            started: _,
            depth_view: _,
            render_scale: _,
            scaled: _,
            cull_readback: _,
            suspended: _,
            drew_frame: _,
            adapter_info: _,
            pacing: _,
            offscreen: _,
            capture_requested: _,
            screenshot: _,
            present_modes: _,
            refresh_millihertz: _,
            vsync: _,
            low_latency: _,
            latency: _,
            fullscreen: _,
            last_fog: _,
            frame_uniforms: _,
            frame_arena: _,
            gpu_timer: _,
            gate: _,
            worker: _,
            presented: _,
            last_timings: _,
            input_stamps: _,
            track_presents: _,
            presents: _,
            acquired: _,
            blur_used: _,
            drawable_ahead: _,
            motion_pipeline: _,
            motion_running: _,
            panorama_loaded: _,
            tile_depth: _,
            upscale_pipeline: _,
            upscaler: _,
            // The pack is a setting of the player, not of the game.
            v774: _,
            shader_frame: _,
            shaders: _,
            glsl: _,
            shader_failure: _,
            shader_build: _,
            build_inline: _,
            #[cfg(test)]
                built_on: _,
        } = self;
        world.leave_game();
        still.forget();
        ui.set_mc_font(None);
        *blur_background = false;
        *blur_look = BlurLook::default();
        entities.clear();
        entities_v774.clear();
        hand_v774.clear();
        gui_v774.clear();
        *gui_v774_at = None;
        *gui_v774_window = None;
        gui_entities.clear();
        hand_entities.clear();
        outline_target.clear();
        outline_shape.set(&[]);
        *outline_blended = false;
        water_overlay.set_view(None);
        screen_overlay.set_view(OverlayView::default());
        clouds.set_layer(None);
        *cloud_ticks = 0.0;
        *cloud_weather = Weather::default();
        *starfield_ticks = 0.0;
        *starfield_backdrop = false;
        *end_sky = false;
        *flash_now = None;
        *border_now = None;
        *view_bob = Bobbing::default();
        *view_roll = 0.0;
        *view_warp = Mat4::IDENTITY;
        *hand_fov_scale = 1.0;
        *hand_offset = Mat4::IDENTITY;
        *motion_weight = None;
        *sky_preview = None;
        *hit_colour = (VANILLA_HIT_COLOUR, VANILLA_HURT_FLASH);
        *panorama_active = false;
        *panorama_plain = false;
        *panorama_time = 0.0;
        particle_batch.clear();
        crack_list.clear();
        face_crack_list.clear();
        *behind_glass = None;
        *sky_words = None;
        *fixed_seconds = None;
        self.set_custom_sky(None);
        self.set_outline_style(OutlineStyle::default());
        self.set_camera_overlay_texture(None);
        self.set_rain_columns(&[], 0);
        self.set_bolts(&[]);
        self.set_modern_crumbs(false);
        self.set_weather(WeatherView::default());
        self.set_sky_state(SkyState::default());
    }

    pub fn free_classic_tiles(&mut self) {
        self.tiles.free();
    }

    pub fn free_modern_sheets(&mut self) {
        self.entities_v774_renderer.free_sheets();
    }
}

#[cfg(test)]
mod tests {
    use mako_assets::Image;

    use super::*;
    use crate::clouds::MODERN_LAYER;
    use crate::crack::Crack;
    use crate::custom_sky::{CustomSkyLook, SkySource};
    use crate::daylight::Dimension;
    use crate::sky_words::SkyWords;
    use crate::water_overlay::WaterView;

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
        pollster::block_on(Renderer::offscreen(
            &instance,
            (64, 64),
            &crate::checker_atlas(),
        ))
        .unwrap()
    }

    #[test]
    fn each_version_frees_the_sheets_only_it_draws() {
        let mut r = renderer();
        let sheet = Image {
            width: mako_assets::TILE_SHEET_WIDTH,
            height: mako_assets::TILE_SHEET_HEIGHT,
            rgba: vec![
                255;
                (mako_assets::TILE_SHEET_WIDTH * mako_assets::TILE_SHEET_HEIGHT * 4) as usize
            ],
        };
        let cell = vec![255; 128 * 128 * 4];
        for _ in 0..2 {
            assert!(r.set_tile_sheet(&sheet));
            assert!(r.tiles.holds_sheet());
            r.leave_game();
            r.free_classic_tiles();
            assert!(!r.tiles.holds_sheet());

            assert!(r.write_entity_v774_texture(0, [128, 128], &cell));
            assert!(r.write_map_v774(0, &cell));
            r.set_modern_crumbs(true);
            assert!(r.entities_v774_renderer.holds_sheets());
            r.leave_game();
            r.free_modern_sheets();
            assert!(!r.entities_v774_renderer.holds_sheets());
            let camera = crate::Camera::new(glam::Vec3::ZERO, 0.0, 0.0);
            assert!(r.capture(&camera).is_ok());
            assert!(!r.entities_v774_renderer.holds_sheets());
        }
    }

    /// All that a game can leave behind, by name.
    fn state(r: &Renderer) -> Vec<(&'static str, String)> {
        let world = &r.world;
        vec![
            ("light", format!("{:?}", world.light_params())),
            ("more light", format!("{:?}", world.light_extra())),
            ("lighting", format!("{:?}", world.lighting())),
            ("boss bar", format!("{:?}", world.boss_darken())),
            ("tiles", format!("{:?}", world.has_tile_table())),
            ("fades", format!("{:?}", world.fades())),
            ("sky", format!("{:?}", r.sky_state)),
            ("weather", format!("{:?}", r.weather)),
            ("cloud layer", format!("{:?}", r.clouds.layer())),
            (
                "cloud weather",
                format!("{:?} {}", r.cloud_weather, r.cloud_ticks),
            ),
            (
                "End",
                format!(
                    "{} {} {} {} {}",
                    r.starfield_ticks,
                    r.starfield_backdrop,
                    r.end_sky,
                    r.flash_now.is_some(),
                    r.border_now.is_some()
                ),
            ),
            (
                "mods",
                format!(
                    "{:?} {:?} {} {:?}",
                    r.hit_colour,
                    r.motion_weight,
                    r.sky.custom_look().is_some(),
                    r.outline.style()
                ),
            ),
            ("words in the sky", format!("{}", r.sky_words.is_some())),
            ("overlay", format!("{:?}", r.screen_overlay.view())),
            (
                "worn block",
                format!("{}", r.screen_overlay.has_camera_overlay()),
            ),
            ("water", format!("{}", r.water_overlay.is_shown())),
            ("blur", format!("{} {:?}", r.blur_background, r.blur_look)),
            (
                "view",
                format!("{:?} {} {:?}", r.view_bob, r.view_roll, r.view_warp),
            ),
            ("hand", format!("{} {:?}", r.hand_fov_scale, r.hand_offset)),
            (
                "panorama",
                format!(
                    "{} {} {}",
                    r.panorama_active, r.panorama_plain, r.panorama_time
                ),
            ),
            (
                "models",
                format!(
                    "{} {} {} {:?} {:?}",
                    r.entities_v774.is_empty(),
                    r.hand_v774.is_empty(),
                    r.gui_v774.is_empty(),
                    r.gui_v774_at,
                    r.gui_v774_window
                ),
            ),
            ("outline", format!("{:?}", r.outline_target)),
            (
                "cracks",
                format!("{} {}", r.crack_list.len(), r.face_crack_list.len()),
            ),
        ]
    }

    /// Everything the 1.21.11 game sets while it runs, and what the mods of 1.8.9 set, each to
    /// something a new renderer has not.
    #[test]
    fn a_game_that_ends_leaves_nothing_on_the_renderer() {
        let mut r = renderer();
        let new = state(&r);
        let image = Image {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        };
        let quad = crate::v774::MobQuad {
            corners: [
                glam::Vec3::ZERO,
                glam::Vec3::X,
                glam::Vec3::ONE,
                glam::Vec3::Y,
            ],
            uvs: [[0.0; 2]; 4],
            normal: glam::Vec3::Y,
            part: "body",
            overlay: false,
            translucent: false,
        };
        r.set_darkness(0.4, 0.3);
        r.set_fullbright(1.0);
        r.set_hit_colour([0.0, 1.0, 0.0], 1.0);
        r.set_motion_blur(Some(0.5));
        r.set_custom_sky(Some(CustomSkyLook {
            source: SkySource::Pack,
            brightness: 1.0,
            speed: 1.0,
            sun: true,
            moon: true,
            stars: true,
        }));
        r.set_sky_words(Some(SkyWords {
            line: None,
            size: 1.0,
            color: None,
        }));
        r.set_outline_style(OutlineStyle {
            width: 9.0,
            ..OutlineStyle::default()
        });
        r.set_boss_darken(1.0);
        r.set_torch_flicker(0.7);
        r.world_mut().set_tile_table(vec![[0.0; 4]]);
        r.world_mut().advance_fades(0.75, glam::Vec3::ZERO, 0.1);
        r.set_weather(WeatherView {
            rain: 1.0,
            thunder: 1.0,
            ..WeatherView::default()
        });
        r.set_sky_state(SkyState {
            time: 18000.0,
            dimension: Dimension::Nether,
            dimension_light: Some(crate::v774::sky_light::DimensionLight::named(
                "minecraft:the_nether",
            )),
            night_vision: 1.0,
            ..SkyState::default()
        });
        r.set_cloud_layer(Some(MODERN_LAYER));
        r.set_cloud_weather(1.0, 1.0);
        r.set_cloud_ticks(77.0);
        r.set_starfield_ticks(5.0);
        r.set_starfield_backdrop(true);
        r.set_end_sky(true);
        r.set_end_flash(Some((crate::v774::end_flash::EndFlash::at(100.0), 1.0)));
        r.set_border(Some(crate::v774::border::BorderView {
            edges: [-5.0, -5.0, 5.0, 5.0],
            color: crate::v774::border::STANDS,
            reach: 192.0,
            seconds: 0.0,
        }));
        r.set_screen_overlay(OverlayView {
            freeze: Some(1.0),
            nausea: Some(1.0),
            ..OverlayView::default()
        });
        r.set_camera_overlay_texture(Some((&image, false)));
        r.set_water_view(Some(WaterView {
            brightness: 1.0,
            yaw_degrees: 0.0,
            pitch_degrees: 0.0,
            alpha: 1.0,
        }));
        r.set_background_blur(true);
        r.set_background_look(BlurLook::MENU);
        r.set_view_bob(Bobbing {
            walked: 1.0,
            amount: 1.0,
            tilt: 1.0,
        });
        r.set_view_warp(Mat4::from_scale(glam::Vec3::splat(2.0)));
        r.set_hand_fov_scale(0.5);
        r.set_plain_panorama(Some(3.0));
        r.set_outline_boxes(&[(glam::Vec3::ZERO, glam::Vec3::ONE)]);
        r.set_cracks(&[Crack {
            block: [0; 3],
            min: glam::Vec3::ZERO,
            max: glam::Vec3::ONE,
            stage: 3,
            model: None,
        }]);
        for mesh in [&mut r.entities_v774, &mut r.hand_v774, &mut r.gui_v774] {
            mesh.push(&[quad], false, 0, [64, 64], 1.0, false);
        }
        r.set_gui_v774_at(Some((1.0, 2.0)));
        r.set_gui_v774_window(Some([1, 2, 3, 4]));
        let untouched: Vec<_> = state(&r)
            .into_iter()
            .zip(&new)
            .filter(|(now, before)| now == *before)
            .map(|(now, _)| now.0)
            .collect();
        assert!(untouched.is_empty(), "never set here: {untouched:?}");
        r.leave_game();
        assert_eq!(state(&r), new);
    }
}
