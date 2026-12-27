//! Reader of the views that `PixelProbe.java` in tools/oracle-189 records.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use glam::{DVec3, Mat4};
use mako_render::daylight::Lighting;

use crate::Result;
use crate::input::Input;

const MAGIC: &[u8; 8] = b"MKPIXL01";
const GL_LINEAR: i32 = 0x2601;
const END: i32 = 1;

pub struct Light {
    pub inputs: Lighting,
    pub label: String,
    /// The light texture as red, green, blue: 16 block levels per sky level.
    pub texture: Vec<[u8; 3]>,
}

pub enum Fog {
    Linear { start: f32, end: f32 },
    Exponential { density: f32 },
}

pub struct View {
    pub name: String,
    pub projection: Mat4,
    pub model_view: Mat4,
    pub feet: DVec3,
    pub fog: Fog,
    pub fog_color: [f32; 3],
    pub light: Light,
    pub width: u32,
    pub height: u32,
    /// Red, green, blue, top row first.
    pub pixels: Vec<[u8; 3]>,
}

pub struct Pixels {
    pub lights: Vec<Light>,
    pub views: Vec<View>,
}

fn light(input: &mut Input) -> Result<Light> {
    let (sun, gamma, ambient, flicker) = (input.f32()?, input.f32()?, input.f32()?, input.f32()?);
    let mut texture = Vec::with_capacity(256);
    for _ in 0..256 {
        let [_, r, g, b] = input.array()?;
        texture.push([r, g, b]);
    }
    Ok(Light {
        inputs: Lighting {
            sun,
            gamma,
            ambient,
            flicker,
            end: false,
            night_vision: 0.0,
            fullbright: 0.0,
            sky_rg: 0.0,
            sky_b: 0.0,
            boss_darkness: 0.0,
        },
        label: String::new(),
        texture,
    })
}

fn lights(input: &mut Input) -> Result<Vec<Light>> {
    let mut lights = Vec::new();
    while input.flag()? {
        let dimension = input.i32()?;
        let mut light = light(input)?;
        light.inputs.end = dimension == END;
        light.inputs.night_vision = input.f32()?;
        let i = &light.inputs;
        light.label = format!(
            "dimension {dimension}, sun {:.2}, gamma {}, flicker {}, night vision {:.2}",
            i.sun, i.gamma, i.flicker, i.night_vision
        );
        lights.push(light);
    }
    Ok(lights)
}

fn matrix(input: &mut Input) -> Result<Mat4> {
    let mut cells = [0.0; 16];
    for cell in &mut cells {
        *cell = input.f32()?;
    }
    Ok(Mat4::from_cols_array(&cells))
}

/// The projection, the view and the place of the feet.
pub fn camera(input: &mut Input) -> Result<(Mat4, Mat4, DVec3)> {
    let (projection, model_view) = (matrix(input)?, matrix(input)?);
    let feet = DVec3::new(input.f64()?, input.f64()?, input.f64()?);
    Ok((projection, model_view, feet))
}

pub fn view(input: &mut Input, name: String) -> Result<View> {
    let (projection, model_view, feet) = camera(input)?;
    let mode = input.i32()?;
    let _distance_mode = input.i32()?;
    let (start, end, density) = (input.f32()?, input.f32()?, input.f32()?);
    let fog = if mode == GL_LINEAR {
        Fog::Linear { start, end }
    } else {
        Fog::Exponential { density }
    };
    let fog_color = [input.f32()?, input.f32()?, input.f32()?];
    let light = light(input)?;
    let (width, height) = (input.len()?, input.len()?);
    let rows = input.bytes(width * height * 3)?;
    let pixels = rows
        .chunks_exact(width * 3)
        .rev()
        .flat_map(|row| row.as_chunks::<3>().0.iter().copied())
        .collect();
    Ok(View {
        name,
        projection,
        model_view,
        feet,
        fog,
        fog_color,
        light,
        width: width as u32,
        height: height as u32,
        pixels,
    })
}

pub fn read(path: &Path) -> Result<Pixels> {
    let mut bytes = Vec::new();
    GzDecoder::new(BufReader::new(File::open(path)?)).read_to_end(&mut bytes)?;
    let mut input = Input::new(bytes);
    if &input.array::<8>()? != MAGIC {
        return Err("not a pixel recording, or an old one: record it again".into());
    }
    let lights = lights(&mut input)?;
    let mut views = Vec::new();
    while input.flag()? {
        let name = input.text()?;
        views.push(view(&mut input, name)?);
    }
    Ok(Pixels { lights, views })
}
