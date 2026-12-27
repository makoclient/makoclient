//! Colours and fog of the 1.8.9 sky, in the steps of the client.

use mako_world::Medium;

use crate::boss_darkness::darkened;
use crate::daylight::{
    Dimension, Environment, FOG_BASE, FogShape, SkyState, UNLIMITED_FOG_CHUNKS, WeatherView,
    biome_sky_color, blindness_fog_end, blindness_fog_scale, celestial_angle, fluid_fog_density,
    horizon_glow_with, luminance, night_vision_scale, star_brightness, weathered_fog_color,
    weathered_sky_color,
};

const NETHER_FOG: [f32; 3] = [0.2, 0.03, 0.03];
const END_FOG: [f32; 3] = [0.094_117_65, 0.075_294_12, 0.094_117_65];
const LAVA_FOG: [f32; 3] = [0.6, 0.1, 0.0];
const WATER_FOG: [f32; 3] = [0.02, 0.02, 0.2];
const RESPIRATION_LIGHT: f32 = 0.2;
const BREATHING_SCALE: f32 = 0.3;
const BREATHING_LIGHT: f32 = 0.6;
const SUNRISE_MIN_CHUNKS: u32 = 4;
const HORIZON: f32 = 63.0;
const VOID_FADE: f32 = 0.031_25;
const THICK_FOG_START: f32 = 0.05;
const THICK_FOG_END: f32 = 0.5;
const THICK_FOG_MAX: f32 = 192.0;
const BLIND_FOG_START: f32 = 0.25;
const BLIND_SKY_END: f32 = 0.8;
const CLOUD_GREY: f32 = 0.95;

/// Through the sine table of the client.
fn brightness(angle: f32) -> f32 {
    (mako_physics::cos(angle * std::f32::consts::TAU) * 2.0 + 0.5).clamp(0.0, 1.0)
}

fn mix(from: [f32; 3], to: [f32; 3], part: f32) -> [f32; 3] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part)
}

/// The client keeps the colour of a biome's sky in 8 bits.
fn sky(state: &SkyState, angle: f32, weather: WeatherView) -> [f32; 3] {
    if state.dimension == Dimension::End {
        return [0.0; 3];
    }
    let biome = biome_sky_color(state.temperature).map(|c| (c * 255.0).floor() / 255.0);
    weathered_sky_color(biome.map(|c| c * brightness(angle)), weather)
}

fn air_fog(
    state: &SkyState,
    angle: f32,
    sky: [f32; 3],
    chunks: u32,
    weather: WeatherView,
) -> [f32; 3] {
    let mut fog = match state.dimension {
        Dimension::Nether => NETHER_FOG,
        Dimension::End => END_FOG,
        Dimension::Overworld => {
            let f = brightness(angle);
            let light = [f * 0.94 + 0.06, f * 0.94 + 0.06, f * 0.91 + 0.09];
            std::array::from_fn(|i| FOG_BASE[i] * light[i])
        }
    };
    if chunks >= SUNRISE_MIN_CHUNKS
        && state.dimension == Dimension::Overworld
        && let Some(glow) = horizon_glow_with(angle, mako_physics::sin, mako_physics::cos)
    {
        let toward = if glow.east { 1.0 } else { -1.0 };
        fog = mix(
            fog,
            glow.color,
            (state.look[0] * toward).max(0.0) * glow.alpha,
        );
    }
    let near = 1.0 - (0.25 + 0.75 * chunks as f32 / 32.0).powf(0.25);
    weathered_fog_color(mix(fog, sky, near), weather)
}

fn fog(state: &SkyState, angle: f32, sky: [f32; 3], chunks: u32, weather: WeatherView) -> [f32; 3] {
    let mut fog = match state.medium {
        Medium::Air => air_fog(state, angle, sky, chunks, weather),
        Medium::Lava => LAVA_FOG,
        Medium::Water => {
            let mut light = f32::from(state.respiration) * RESPIRATION_LIGHT;
            if state.water_breathing {
                light = light * BREATHING_SCALE + BREATHING_LIGHT;
            }
            WATER_FOG.map(|c| c + light)
        }
    };
    fog = fog.map(|c| c * state.fog_brightness);
    let mut height = state.eye_y * if state.flat { 1.0 } else { VOID_FADE };
    if state.blindness > 0 {
        height *= blindness_fog_scale(state.blindness);
    }
    if height < 1.0 {
        let k = height.max(0.0).powi(2);
        fog = fog.map(|c| c * k);
    }
    fog = darkened(fog, state.boss_darkness);
    if state.night_vision > 0.0 {
        fog = night_vision_scale(fog, state.night_vision);
    }
    fog
}

/// The fog in the world and that on the sky.
fn shapes(state: &SkyState, far: f32) -> [FogShape; 2] {
    if state.blindness > 0 {
        let end = blindness_fog_end(state.blindness, far);
        return [
            FogShape::Linear {
                start: end * BLIND_FOG_START,
                end,
            },
            FogShape::Linear {
                start: 0.0,
                end: end * BLIND_SKY_END,
            },
        ];
    }
    let density = fluid_fog_density(state.medium, state.respiration, state.water_breathing);
    if let Some(density) = density {
        return [FogShape::Exponential(density); 2];
    }
    let world = if state.dimension == Dimension::Overworld {
        FogShape::Distance
    } else {
        FogShape::Linear {
            start: far * THICK_FOG_START,
            end: far.min(THICK_FOG_MAX) * THICK_FOG_END,
        }
    };
    [
        world,
        FogShape::Linear {
            start: 0.0,
            end: far,
        },
    ]
}

fn cloud_color(angle: f32, weather: WeatherView) -> [f32; 3] {
    let f = brightness(angle);
    let grey = |color: [f32; 3], share: f32, strength: f32| {
        let keep = 1.0 - strength * CLOUD_GREY;
        let grey = luminance(color) * share;
        color.map(|c| c * keep + grey * (1.0 - keep))
    };
    let [r, g, b] = grey([1.0; 3], 0.6, weather.rain);
    let lit = [
        r * (f * 0.9 + 0.1),
        g * (f * 0.9 + 0.1),
        b * (f * 0.85 + 0.15),
    ];
    grey(lit, 0.2, weather.thunder)
}

pub(crate) fn environment(
    state: SkyState,
    render_chunks: Option<u32>,
    weather: WeatherView,
) -> Environment {
    let chunks = render_chunks
        .unwrap_or(UNLIMITED_FOG_CHUNKS)
        .clamp(1, UNLIMITED_FOG_CHUNKS);
    let far = render_chunks.unwrap_or(UNLIMITED_FOG_CHUNKS).max(1) as f32 * 16.0;
    let overworld = state.dimension == Dimension::Overworld;
    let weather = if overworld {
        weather
    } else {
        WeatherView::default()
    };
    let angle = match state.dimension {
        Dimension::Overworld => celestial_angle(state.time),
        Dimension::Nether => 0.5,
        Dimension::End => 0.0,
    };
    let sky = sky(&state, angle, weather);
    let [shape, sky_fog] = shapes(&state, far);
    Environment {
        dimension: state.dimension,
        angle,
        sky,
        fog: fog(&state, angle, sky, chunks, weather),
        far,
        weather,
        shape,
        bodies_hidden: false,
        fog_start: state
            .fog_start
            .clamp(crate::daylight::FOG_START_FRACTION, 0.99),
        void_drop: state.camera_y - if state.flat { 0.0 } else { HORIZON },
        classic: true,
        sky_drop: state.sky_drop,
        sky_fog,
        clouds: cloud_color(angle, weather),
        void_plane: state.void_plane,
        stars: star_brightness(angle),
    }
}
