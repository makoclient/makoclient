//! The sky and the clouds against the pictures that `SkyProbe.java` in tools/oracle-189 takes of the real client.

use std::fs::File;
use std::io::{BufReader, Read};

use flate2::read::GzDecoder;
use glam::{Mat4, Vec3};
use mako_assets::MinecraftDir;
use mako_render::clouds::{CloudRenderer, CloudSettings, Weather};
use mako_render::daylight::{Dimension, Environment, SkyState, WeatherView};
use mako_render::sky::SkyRenderer;
use mako_world::Medium;

use crate::input::Input;
use crate::judge::Gallery;
use crate::pixels::{self, View};
use crate::render::{COLOR, DEPTH, Shot, Stage};
use crate::{Result, VERSION, traces};

const MAGIC: &[u8; 8] = b"MKSKYS01";
const WATER: i32 = 9;
const LAVA: i32 = 11;
const FANCY: i32 = 2;
/// Of colours from 0 to 1.
const TOLERANCE: f32 = 1.0e-4;

struct Case {
    name: String,
    state: SkyState,
    chunks: u32,
    weather: WeatherView,
    eye_height: f32,
    clouds: i32,
    ticks: i32,
    /// Of the fog, the sky and the clouds.
    colors: [[f32; 3]; 3],
}

fn color(input: &mut Input) -> Result<[f32; 3]> {
    Ok([input.f32()?, input.f32()?, input.f32()?])
}

fn case(input: &mut Input) -> Result<Case> {
    let name = input.text()?;
    let dimension = Dimension::from_id(input.i32()?);
    let time = input.f64()?;
    let chunks = input.i32()? as u32;
    let weather = WeatherView {
        rain: input.f32()?,
        thunder: input.f32()?,
        flash: input.f32()?,
        time: 0.0,
    };
    let temperature = input.f32()?;
    let eye_height = input.f32()?;
    let state = SkyState {
        time,
        dimension,
        temperature,
        fog_brightness: input.f32()?,
        boss_darkness: input.f32()?,
        medium: match input.i32()? {
            WATER => Medium::Water,
            LAVA => Medium::Lava,
            _ => Medium::Air,
        },
        respiration: input.i32()? as u8,
        water_breathing: input.flag()?,
        blindness: input.i32()?,
        night_vision: input.f32()?,
        ..SkyState::default()
    };
    Ok(Case {
        name,
        state,
        chunks,
        weather,
        eye_height,
        clouds: input.i32()?,
        ticks: input.i32()?,
        colors: [color(input)?, color(input)?, color(input)?],
    })
}

impl Case {
    fn environment(&self, view: &View) -> Environment {
        let eye = view.model_view.inverse().transform_point3(Vec3::ZERO);
        let forward = -view.model_view.row(2).truncate();
        let feet = view.feet.y as f32;
        let state = SkyState {
            look: forward.to_array(),
            eye_y: feet,
            camera_y: feet + self.eye_height,
            sky_drop: (-eye).to_array(),
            ..self.state
        };
        Environment::with_weather(state, Some(self.chunks), self.weather)
    }

    fn wrong_colors(&self, env: &Environment) -> Vec<String> {
        let ours = [env.fog, env.sky, env.clouds];
        ["fog", "sky", "clouds"]
            .into_iter()
            .zip(ours.into_iter().zip(self.colors))
            .filter(|(_, (ours, real))| {
                ours.iter()
                    .zip(real)
                    .any(|(a, b)| (a - b).abs() > TOLERANCE)
            })
            .map(|(what, (ours, real))| format!("{}: {what} {ours:?}, really {real:?}", self.name))
            .collect()
    }
}

struct Studio {
    stage: Stage,
    sky: SkyRenderer,
    clouds: CloudRenderer,
}

impl Studio {
    fn draw(&mut self, case: &Case, view: &mut View, clouds: bool) -> Result<Vec<[u8; 3]>> {
        let env = case.environment(view);
        view.fog_color = env.fog;
        let shot = Shot::of(view);
        let feet = (view.feet - shot.origin.as_dvec3()).as_vec3();
        let Stage {
            queue, uniforms, ..
        } = &mut self.stage;
        uniforms.set_origin(shot.origin);
        let around_feet = shot.view_proj * Mat4::from_translation(feet);
        self.sky
            .prepare(uniforms, &around_feet, &env, case.state.time, 0.0);
        let far = env.far * mako_render::clouds::CLASSIC_FAR;
        let near = view.projection;
        view.projection.z_axis.z = -(far + 0.05) / (far - 0.05);
        view.projection.w_axis.z = -2.0 * far * 0.05 / (far - 0.05);
        let wide = Shot::of(view).view_proj;
        view.projection = near;
        self.clouds.prepare(
            uniforms,
            &wide,
            shot.eye + shot.origin.as_vec3(),
            &env,
            f64::from(case.ticks + 1),
            CloudSettings {
                enabled: case.clouds > 0,
                fancy: case.clouds == FANCY,
            },
            Weather::default(),
        );
        uniforms.flush(queue);
        self.stage.picture(view, |pass| {
            self.sky.draw(pass);
            if clouds {
                self.clouds.draw(pass);
            }
        })
    }
}

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn skies_match_the_real_client() -> Result {
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    let stage = Stage::new()?;
    let (device, queue) = (&stage.device, &stage.queue);
    let mut sky = SkyRenderer::new(device, queue, &stage.uniforms, COLOR, DEPTH);
    let (sun, moon) = jar.sky_textures()?;
    assert!(sky.set_textures(&sun, &moon) && sky.set_end_texture(&jar.end_sky_texture()?));
    let mut clouds = CloudRenderer::new(device, queue, &stage.uniforms, COLOR, DEPTH);
    assert!(clouds.set_mask(&stage.uniforms, &jar.cloud_texture()?));
    let mut studio = Studio { stage, sky, clouds };

    let mut bytes = Vec::new();
    let file = File::open(traces().join("block-mesh-189.bin.gz.skies.gz"))?;
    GzDecoder::new(BufReader::new(file)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not such a recording, or an old one: record it again".into());
    }
    let mut gallery = Gallery::new("sky-pixels-189")?;
    let mut wrong = Vec::new();
    while input.flag()? {
        let case = case(&mut input)?;
        for clouds in [false, true] {
            let kind = if clouds { "clouds" } else { "sky" };
            let mut view = pixels::view(&mut input, format!("{}-{kind}", case.name))?;
            if !clouds {
                wrong.extend(case.wrong_colors(&case.environment(&view)));
            }
            if gallery.wants(&view) {
                let ours = studio.draw(&case, &mut view, clouds)?;
                gallery.show(&view, &ours)?;
            }
        }
    }
    println!("{}", wrong.join("\n"));
    gallery.close()?;
    assert!(wrong.is_empty(), "{} colours differ", wrong.len());
    Ok(())
}
