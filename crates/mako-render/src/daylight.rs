use std::f32::consts::PI;

use crate::v774::sky_light::DimensionLight;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use mako_world::Medium;

use crate::v774::fog::{FogMedium, Sight, edge_range, fog_at, sky_at, toward_sky};

pub const DAY_TICKS: f64 = 24000.0;
pub const TICKS_PER_SECOND: f64 = 20.0;
pub const NOON: i64 = 6000;
pub const PLAINS_TEMPERATURE: f32 = 0.8;
pub const UNLIMITED_FOG_CHUNKS: u32 = 32;
pub const FOG_START_FRACTION: f32 = 0.75;

const FOG_BASE: [f32; 3] = [0.752_941_2, 0.847_058_83, 1.0];
const THICK_FOG_START: f32 = 0.05;
const THICK_FOG_END: f32 = 0.5;
const THICK_FOG_RANGE_CAP: f32 = 192.0;
const NETHER_FOG: [f32; 3] = [0.2, 0.03, 0.03];
const END_FOG: [f32; 3] = [0.08, 0.06, 0.1];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dimension {
    #[default]
    Overworld,
    Nether,
    End,
}

impl Dimension {
    pub fn from_id(id: i32) -> Self {
        match id {
            -1 => Self::Nether,
            1 => Self::End,
            _ => Self::Overworld,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyState {
    pub time: f64,
    pub dimension: Dimension,
    pub temperature: f32,
    pub medium: Medium,
    pub respiration: u8,
    pub water_breathing: bool,
    pub blindness: i32,
    pub night_vision: f32,
    pub look: [f32; 3],
    pub fog_brightness: f32,
    pub eye_y: f32,
    /// Height of the camera, which the dark void plane is measured from.
    pub camera_y: f32,
    /// Whether the dark plane under the horizon is drawn. 1.21.11 leaves the fog colour there
    /// while the camera is above the horizon height.
    pub void_plane: bool,
    pub flat: bool,
    pub fog_start: f32,
    /// 1.21.11's fog; `medium`, `respiration`, `water_breathing` and `blindness` are 1.8.9's.
    pub sight: Option<Sight>,
    /// 1.21.11's stars and sun rather than 1.8.9's: the brightness track of its timeline, and no
    /// eye height under the sky.
    pub modern_sky: bool,
    /// The sky colour of the biome around the camera (1.21 biomes name it); `None` derives it
    /// from `temperature` like 1.8.9.
    pub biome_sky: Option<[f32; 3]>,
    /// The base fog colour of the biome around the camera; `None` is the overworld default.
    pub biome_fog: Option<[f32; 3]>,
    /// The light of the 1.21.11 dimension type; `None` is the 1.8.9 light map.
    pub dimension_light: Option<DimensionLight>,
}

impl Default for SkyState {
    fn default() -> Self {
        Self {
            time: NOON as f64,
            dimension: Dimension::Overworld,
            temperature: PLAINS_TEMPERATURE,
            medium: Medium::Air,
            respiration: 0,
            water_breathing: false,
            blindness: 0,
            night_vision: 0.0,
            look: [0.0, 0.0, -1.0],
            fog_brightness: 1.0,
            eye_y: 64.0,
            camera_y: 65.62,
            void_plane: true,
            flat: false,
            fog_start: FOG_START_FRACTION,
            sight: None,
            modern_sky: false,
            biome_sky: None,
            biome_fog: None,
            dimension_light: None,
        }
    }
}

const WATER_FOG_DENSITY: f32 = 0.1;
const RESPIRATION_DENSITY_STEP: f32 = 0.03;
const WATER_BREATHING_DENSITY: f32 = 0.01;
const LAVA_FOG_DENSITY: f32 = 2.0;
const WATER_FOG_BASE: [f32; 3] = [0.02, 0.02, 0.2];
const WATER_FOG_RESPIRATION: f32 = 0.2;
const LAVA_FOG: [f32; 3] = [0.6, 0.1, 0.0];
const BLINDNESS_FOG_END: f32 = 5.0;
const BLINDNESS_FOG_START: f32 = 0.25;
const BLINDNESS_FADE_TICKS: f32 = 20.0;
const FLUID_SKY_RANGE: f32 = 16.0;
const WATER_BREATHING_FOG_SCALE: f32 = 0.3;
const WATER_BREATHING_FOG_LIFT: f32 = 0.6;
const VOID_FOG_FACTOR: f32 = 0.031_25;
const FLAT_VOID_FOG_FACTOR: f32 = 1.0;
pub const VANILLA_HORIZON: f32 = 63.0;
const SUNRISE_FOG_MIN_CHUNKS: u32 = 4;
const SKYLIGHT_SUBTRACT_MAX: f32 = 11.0;
const EYE_FOG_CHASE: f32 = 0.1;

pub fn skylight_subtracted(angle: f32, weather: WeatherView) -> u8 {
    let dark = (1.0 - ((angle * 2.0 * PI).cos() * 2.0 + 0.5)).clamp(0.0, 1.0);
    let day =
        (1.0 - dark) * (1.0 - weather.rain * 5.0 / 16.0) * (1.0 - weather.thunder * 5.0 / 16.0);
    ((1.0 - day) * SKYLIGHT_SUBTRACT_MAX) as u8
}

pub fn light_brightness(level: u8, ambient: f32) -> f32 {
    let dark = 1.0 - f32::from(level.min(15)) / 15.0;
    (1.0 - dark) / (dark * 3.0 + 1.0) * (1.0 - ambient) + ambient
}

pub fn eye_fog_target(brightness: f32, render_chunks: u32) -> f32 {
    let far = render_chunks.min(UNLIMITED_FOG_CHUNKS) as f32 / 32.0;
    brightness * (1.0 - far) + far
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeFog {
    value: f32,
    previous: f32,
    pending: f64,
}

impl Default for EyeFog {
    fn default() -> Self {
        Self {
            value: 1.0,
            previous: 1.0,
            pending: 0.0,
        }
    }
}

impl EyeFog {
    pub fn advance(&mut self, seconds: f32, target: f32) {
        self.pending = (self.pending + f64::from(seconds) * TICKS_PER_SECOND).min(4.0);
        while self.pending >= 1.0 {
            self.pending -= 1.0;
            self.previous = self.value;
            self.value += (target - self.value) * EYE_FOG_CHASE;
        }
    }

    pub fn value(&self) -> f32 {
        self.previous + (self.value - self.previous) * self.pending as f32
    }
}

fn sunrise_fog(fog: [f32; 3], angle: f32, look: [f32; 3]) -> [f32; 3] {
    let Some(glow) = horizon_glow(angle) else {
        return fog;
    };
    let toward = if (angle * 2.0 * PI).sin() > 0.0 {
        -1.0
    } else {
        1.0
    };
    let facing = (look[0] * toward).max(0.0) * glow.alpha;
    if facing <= 0.0 {
        return fog;
    }
    [
        fog[0] * (1.0 - facing) + glow.color[0] * facing,
        fog[1] * (1.0 - facing) + glow.color[1] * facing,
        fog[2] * (1.0 - facing) + glow.color[2] * facing,
    ]
}

pub fn fluid_fog_density(medium: Medium, respiration: u8, water_breathing: bool) -> Option<f32> {
    match medium {
        Medium::Air => None,
        Medium::Lava => Some(LAVA_FOG_DENSITY),
        Medium::Water if water_breathing => Some(WATER_BREATHING_DENSITY),
        Medium::Water => {
            Some((WATER_FOG_DENSITY - f32::from(respiration) * RESPIRATION_DENSITY_STEP).max(0.0))
        }
    }
}

pub fn blindness_fog_end(ticks: i32, far: f32) -> f32 {
    if ticks >= BLINDNESS_FADE_TICKS as i32 {
        BLINDNESS_FOG_END
    } else {
        BLINDNESS_FOG_END + (far - BLINDNESS_FOG_END) * (1.0 - ticks as f32 / BLINDNESS_FADE_TICKS)
    }
}

pub fn blindness_fog_scale(ticks: i32) -> f32 {
    if ticks < BLINDNESS_FADE_TICKS as i32 {
        1.0 - ticks as f32 / BLINDNESS_FADE_TICKS
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FogShape {
    Distance,
    Exponential(f32),
    Linear {
        start: f32,
        end: f32,
    },
    /// 1.21.11: the fog of what the eye is in, besides the one at the edge of the loaded world.
    Modern {
        start: f32,
        end: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DayClock {
    time: f64,
    running: bool,
}

impl Default for DayClock {
    fn default() -> Self {
        Self::fixed(NOON)
    }
}

impl DayClock {
    pub fn fixed(time: i64) -> Self {
        Self {
            time: time as f64,
            running: false,
        }
    }

    pub fn set(&mut self, time_of_day: i64) {
        self.running = time_of_day >= 0;
        self.time = time_of_day.unsigned_abs() as f64;
    }

    pub fn advance(&mut self, seconds: f32) {
        if self.running {
            self.time = (self.time + f64::from(seconds) * TICKS_PER_SECOND) % (DAY_TICKS * 8.0);
        }
    }

    pub fn time(&self) -> f64 {
        self.time
    }
}

pub fn celestial_angle(time: f64) -> f32 {
    let t = (time.rem_euclid(DAY_TICKS) / DAY_TICKS - 0.25).rem_euclid(1.0) as f32;
    let a = 1.0 - ((t * PI).cos() + 1.0) / 2.0;
    t + (a - t) / 3.0
}

pub fn brightness(angle: f32) -> f32 {
    ((angle * 2.0 * PI).cos() * 2.0 + 0.5).clamp(0.0, 1.0)
}

pub fn sun_brightness(angle: f32) -> f32 {
    let dark = (1.0 - ((angle * 2.0 * PI).cos() * 2.0 + 0.2)).clamp(0.0, 1.0);
    (1.0 - dark) * 0.8 + 0.2
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeatherView {
    pub rain: f32,
    pub thunder: f32,
    pub flash: f32,
    pub time: f32,
    /// Whether lightning lights the 1.21.11 world now.
    pub lit: bool,
    /// How far a 1.21.11 lightning flash has come up in the sky, 0 to 1.
    pub sky_flash: f32,
}

impl WeatherView {
    pub fn is_calm(&self) -> bool {
        self.rain <= 0.0 && self.thunder <= 0.0 && self.flash <= 0.0 && self.sky_flash <= 0.0
    }

    pub fn clamped(self) -> Self {
        Self {
            rain: self.rain.clamp(0.0, 1.0),
            thunder: self.thunder.clamp(0.0, 1.0),
            flash: self.flash.clamp(0.0, 1.0),
            time: self.time,
            lit: self.lit,
            sky_flash: self.sky_flash.clamp(0.0, 1.0),
        }
    }
}

pub fn weathered_sun_brightness(angle: f32, weather: WeatherView) -> f32 {
    if weather.flash > 0.0 {
        return 1.0;
    }
    let dark = (1.0 - ((angle * 2.0 * PI).cos() * 2.0 + 0.2)).clamp(0.0, 1.0);
    let day =
        (1.0 - dark) * (1.0 - weather.rain * 5.0 / 16.0) * (1.0 - weather.thunder * 5.0 / 16.0);
    day * 0.8 + 0.2
}

fn luminance(color: [f32; 3]) -> f32 {
    color[0] * 0.3 + color[1] * 0.59 + color[2] * 0.11
}

fn desaturate(color: [f32; 3], gray: f32, strength: f32) -> [f32; 3] {
    let keep = 1.0 - strength * 0.75;
    color.map(|c| c * keep + gray * (1.0 - keep))
}

/// The full 1.21.11 flash and its colour: at one height over the horizon it takes the black night
/// sky from (4, 4, 8) to (31, 32, 43) and the noon sky from 141 to 148 and higher up from 127 to
/// 136 in the red (`1.21.11-weather-probe`, run 52115887885).
const MODERN_FLASH: f32 = 0.2;
const MODERN_FLASH_COLOR: [f32; 3] = [0.7, 0.7, 0.94];

pub fn weathered_sky_color(color: [f32; 3], weather: WeatherView) -> [f32; 3] {
    let mut out = color;
    if weather.rain > 0.0 {
        out = desaturate(out, luminance(out) * 0.6, weather.rain);
    }
    if weather.thunder > 0.0 {
        out = desaturate(out, luminance(out) * 0.2, weather.thunder);
    }
    if weather.sky_flash > 0.0 {
        let f = weather.sky_flash * MODERN_FLASH;
        out = std::array::from_fn(|i| out[i] + (MODERN_FLASH_COLOR[i] - out[i]) * f);
    }
    if weather.flash > 0.0 {
        let f = weather.flash * 0.45;
        let flash = [0.8, 0.8, 1.0];
        out = [
            out[0] * (1.0 - f) + flash[0] * f,
            out[1] * (1.0 - f) + flash[1] * f,
            out[2] * (1.0 - f) + flash[2] * f,
        ];
    }
    out
}

/// The share of rain and of thunder in the 1.21.11 sky: rain counts as far as it is over the
/// thunder. Fitted to the horizon and the sky of 50 frames (`1.21.11-world-look`, run
/// 52115895737): thunder 0.3 darkens the horizon by a tenth, not by a fifth.
fn storm_shares(weather: WeatherView) -> (f32, f32) {
    ((weather.rain - weather.thunder).max(0.0), weather.thunder)
}

/// [`weathered_sky_color`] for 1.21.11, the same at full rain and at full thunder.
pub fn modern_storm_sky(color: [f32; 3], weather: WeatherView) -> [f32; 3] {
    let (rain, thunder) = storm_shares(weather);
    let calm = WeatherView {
        rain,
        thunder: 0.0,
        ..weather
    };
    let gray = luminance(color) * 0.2175;
    let keep = 1.0 - 0.9375 * thunder;
    let stormy = color.map(|c| c * keep + gray * thunder);
    weathered_sky_color(stormy, calm)
}

/// [`weathered_fog_color`] for 1.21.11.
pub fn modern_storm_fog(color: [f32; 3], weather: WeatherView) -> [f32; 3] {
    let (rain, thunder) = storm_shares(weather);
    let factor = |rainy: f32, stormy: f32| (1.0 - rainy * rain) * (1.0 - stormy * thunder);
    let [r, g, b] = color;
    let red_green = factor(0.5, 0.75);
    [r * red_green, g * red_green, b * factor(0.4, 0.7)]
}

pub fn weathered_fog_color(color: [f32; 3], weather: WeatherView) -> [f32; 3] {
    let mut out = color;
    if weather.rain > 0.0 {
        let k = 1.0 - weather.rain * 0.5;
        out = [out[0] * k, out[1] * k, out[2] * (1.0 - weather.rain * 0.4)];
    }
    if weather.thunder > 0.0 {
        let k = 1.0 - weather.thunder * 0.5;
        out = out.map(|c| c * k);
    }
    out
}

pub fn sky_body_alpha(weather: WeatherView) -> f32 {
    1.0 - weather.rain.clamp(0.0, 1.0)
}

pub fn star_brightness(angle: f32) -> f32 {
    let b = 1.0 - ((angle * 2.0 * PI).cos() * 2.0 + 0.25).clamp(0.0, 1.0);
    b * b * 0.5
}

/// 1.21.11's star brightness by the day time, the `star_brightness` track of the jar's
/// `data/minecraft/timeline/day.json`. Frames of the real client show stars `v * v * 255` over
/// the sky for these values, so the stars are added onto it with `v` as colour and as alpha.
fn timeline_star_brightness(time: f64) -> f32 {
    const KEYS: [(f64, f32); 12] = [
        (92.0, 0.037),
        (627.0, 0.0),
        (11373.0, 0.0),
        (11732.0, 0.016),
        (11959.0, 0.044),
        (12399.0, 0.143),
        (12729.0, 0.258),
        (13228.0, 0.5),
        (22772.0, 0.5),
        (23032.0, 0.364),
        (23356.0, 0.225),
        (23758.0, 0.101),
    ];
    let mut now = time.rem_euclid(DAY_TICKS);
    if now < KEYS[0].0 {
        now += DAY_TICKS;
    }
    let mut from = KEYS[KEYS.len() - 1];
    let mut to = (KEYS[0].0 + DAY_TICKS, KEYS[0].1);
    for pair in KEYS.windows(2) {
        if now >= pair[0].0 && now < pair[1].0 {
            (from, to) = (pair[0], pair[1]);
        }
    }
    let step = ((now - from.0) / (to.0 - from.0)) as f32;
    from.1 + (to.1 - from.1) * step
}

pub fn moon_phase(time: f64) -> u32 {
    (time.div_euclid(DAY_TICKS) as i64).rem_euclid(8) as u32
}

fn hsb(hue: f32, saturation: f32, value: f32) -> [f32; 3] {
    let h = (hue - hue.floor()) * 6.0;
    let f = h - h.floor();
    let p = value * (1.0 - saturation);
    let q = value * (1.0 - saturation * f);
    let t = value * (1.0 - saturation * (1.0 - f));
    match h as u32 {
        0 => [value, t, p],
        1 => [q, value, p],
        2 => [p, value, t],
        3 => [p, q, value],
        4 => [t, p, value],
        _ => [value, p, q],
    }
}

pub fn biome_sky_color(temperature: f32) -> [f32; 3] {
    let k = (temperature / 3.0).clamp(-1.0, 1.0);
    hsb(0.622_222_24 - k * 0.05, 0.5 + k * 0.1, 1.0)
}

pub fn sky_color(angle: f32, temperature: f32) -> [f32; 3] {
    let f = brightness(angle);
    biome_sky_color(temperature).map(|c| c * f)
}

pub fn fog_color(angle: f32, sky: [f32; 3], render_chunks: u32) -> [f32; 3] {
    fog_color_from(FOG_BASE, angle, sky, render_chunks)
}

/// [`fog_color`] with the biome's own base fog colour.
pub fn fog_color_from(
    fog_base: [f32; 3],
    angle: f32,
    sky: [f32; 3],
    render_chunks: u32,
) -> [f32; 3] {
    let f = brightness(angle);
    let base = [
        fog_base[0] * (f * 0.94 + 0.06),
        fog_base[1] * (f * 0.94 + 0.06),
        fog_base[2] * (f * 0.91 + 0.09),
    ];
    let blend =
        1.0 - (0.25 + 0.75 * render_chunks.min(UNLIMITED_FOG_CHUNKS) as f32 / 32.0).powf(0.25);
    [
        base[0] + (sky[0] - base[0]) * blend,
        base[1] + (sky[1] - base[1]) * blend,
        base[2] + (sky[2] - base[2]) * blend,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glow {
    pub color: [f32; 3],
    pub alpha: f32,
    pub east: bool,
}

pub fn horizon_glow(angle: f32) -> Option<Glow> {
    let c = (angle * 2.0 * PI).cos();
    if c <= -0.4 || c >= 0.4 {
        return None;
    }
    let s = c / 0.4 * 0.5 + 0.5;
    let alpha = 1.0 - (1.0 - (s * PI).sin()) * 0.99;
    Some(Glow {
        color: [s * 0.3 + 0.7, s * s * 0.7 + 0.2, 0.2],
        alpha: alpha * alpha,
        east: (angle * 2.0 * PI).sin() < 0.0,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Environment {
    pub dimension: Dimension,
    pub angle: f32,
    pub sky: [f32; 3],
    pub fog: [f32; 3],
    /// What is behind everything.
    pub backdrop: [f32; 3],
    pub far: f32,
    pub weather: WeatherView,
    pub shape: FogShape,
    pub bodies_hidden: bool,
    /// Where the fog of the sky is thickest.
    pub sky_far: f32,
    /// 1.21.11 shows no clouds from under water and none with blindness or darkness.
    pub clouds: bool,
    pub fog_start: f32,
    /// How far the dark void plane lies below the eye: the eye height above the horizon (63, 0 in a
    /// superflat world), or 0 at and below it (the plane then stays 16 blocks down).
    pub void_drop: f32,
    pub void_plane: bool,
    pub stars: f32,
    pub modern_sky: bool,
}

impl Environment {
    pub fn new(state: SkyState, render_chunks: Option<u32>) -> Self {
        Self::with_weather(state, render_chunks, WeatherView::default())
    }

    pub fn with_weather(state: SkyState, render_chunks: Option<u32>, weather: WeatherView) -> Self {
        let chunks = render_chunks.unwrap_or(UNLIMITED_FOG_CHUNKS).max(1);
        let mut far = chunks as f32 * 16.0;
        let angle = celestial_angle(state.time);
        let (mut sky, mut fog) = match state.dimension {
            Dimension::Overworld => {
                let modern = state.sight.is_some();
                let lit = match state.biome_sky {
                    Some(biome) if modern => sky_at(state.time, biome),
                    Some(biome) => biome.map(|c| c * brightness(angle)),
                    None => sky_color(angle, state.temperature),
                };
                let sky = if modern {
                    modern_storm_sky(lit, weather)
                } else {
                    weathered_sky_color(lit, weather)
                };
                let base = state.biome_fog.unwrap_or(FOG_BASE);
                let mut fog = if modern {
                    toward_sky(fog_at(state.time, base), sky, chunks)
                } else {
                    fog_color_from(base, angle, sky, chunks)
                };
                if chunks >= SUNRISE_FOG_MIN_CHUNKS {
                    fog = sunrise_fog(fog, angle, state.look);
                }
                let fog = if modern {
                    modern_storm_fog(fog, weather)
                } else {
                    weathered_fog_color(fog, weather)
                };
                (sky, fog)
            }
            Dimension::Nether => {
                let fog = state
                    .biome_fog
                    .map_or(NETHER_FOG, |fog| toward_sky(fog, [0.0; 3], chunks));
                (fog, fog)
            }
            Dimension::End => {
                let fog = match state.biome_fog {
                    Some(fog) if state.sight.is_some() => toward_sky(fog, [0.0; 3], chunks),
                    Some(fog) => fog,
                    None => END_FOG,
                };
                (state.biome_sky.unwrap_or(fog), fog)
            }
        };
        let mut shape = FogShape::Distance;
        let mut hidden = false;
        let mut sky_far = None;
        let mut clouds = true;
        let density = fluid_fog_density(state.medium, state.respiration, state.water_breathing);
        if let Some(density) = density {
            fog = if state.medium == Medium::Lava {
                LAVA_FOG
            } else {
                let mut boost = f32::from(state.respiration) * WATER_FOG_RESPIRATION;
                if state.water_breathing {
                    boost = boost * WATER_BREATHING_FOG_SCALE + WATER_BREATHING_FOG_LIFT;
                }
                WATER_FOG_BASE.map(|c| c + boost)
            };
            shape = FogShape::Exponential(density);
            far = far.min(FLUID_SKY_RANGE);
            hidden = true;
        }
        if density.is_none() && state.dimension != Dimension::Overworld {
            shape = FogShape::Linear {
                start: far * THICK_FOG_START,
                end: far.min(THICK_FOG_RANGE_CAP) * THICK_FOG_END,
            };
        }
        let dim = state.fog_brightness.clamp(0.0, 1.0);
        fog = fog.map(|c| c * dim);
        let mut void = state.eye_y
            * if state.flat {
                FLAT_VOID_FOG_FACTOR
            } else {
                VOID_FOG_FACTOR
            };
        if state.blindness > 0 {
            void *= blindness_fog_scale(state.blindness);
            if density.is_none() {
                let end = blindness_fog_end(state.blindness, far);
                shape = FogShape::Linear {
                    start: end * BLINDNESS_FOG_START,
                    end,
                };
                far = far.min(end);
                hidden = blindness_fog_scale(state.blindness) < 1.0;
            }
        }
        if void < 1.0 {
            let k = void.max(0.0) * void.max(0.0);
            fog = fog.map(|c| c * k);
            if state.blindness > 0 {
                sky = sky.map(|c| c * k);
            }
        }
        if let Some(sight) = state.sight {
            let view = chunks as f32 * 16.0;
            let [start, end] = sight.range(view);
            shape = FogShape::Modern { start, end };
            fog = sight.color(fog, state.night_vision);
            let water = sight.medium == FogMedium::Water;
            hidden = !(water || sight.medium == FogMedium::Air) || sight.hides_sky();
            clouds = !hidden && !water;
            if hidden {
                sky = fog;
            } else if water {
                // Looking up through the water, the sky's fog ends where the water's does.
                sky_far = Some(end.min(view));
            }
        } else if state.night_vision > 0.0 {
            fog = night_vision_scale(fog, state.night_vision);
        }
        if density.is_some() {
            sky = fog;
        }
        Self {
            dimension: state.dimension,
            angle,
            sky,
            fog,
            backdrop: if state.sight.is_some() && state.dimension == Dimension::End {
                sky
            } else {
                fog
            },
            far,
            weather: if state.dimension == Dimension::Overworld {
                weather
            } else {
                WeatherView::default()
            },
            shape,
            bodies_hidden: hidden,
            sky_far: sky_far.unwrap_or(far),
            clouds,
            fog_start: state.fog_start.clamp(FOG_START_FRACTION, 0.99),
            void_drop: (state.camera_y - if state.flat { 0.0 } else { VANILLA_HORIZON }).max(0.0),
            void_plane: state.void_plane
                && state
                    .sight
                    .is_none_or(|sight| sight.medium == FogMedium::Air),
            modern_sky: state.modern_sky,
            stars: if state.modern_sky {
                timeline_star_brightness(state.time)
            } else {
                star_brightness(angle)
            },
        }
    }

    pub fn body_alpha(&self) -> f32 {
        if self.bodies_hidden {
            0.0
        } else {
            sky_body_alpha(self.weather)
        }
    }

    pub fn fog_uniform(&self, eye: Vec3) -> FogUniform {
        self.fog_uniform_to(eye, self.far)
    }

    pub fn fog_uniform_to(&self, eye: Vec3, far: f32) -> FogUniform {
        match self.shape {
            FogShape::Distance => FogUniform::new(self.fog, eye, far * self.fog_start, far),
            FogShape::Exponential(density) => FogUniform::exponential(self.fog, eye, density),
            FogShape::Linear { start, end } => FogUniform::new(self.fog, eye, start, end),
            FogShape::Modern { start, end } => {
                FogUniform::new(self.fog, eye, start, end).with_edge(edge_range(far))
            }
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct FogUniform {
    color_end: [f32; 4],
    eye_start: [f32; 4],
    hit: [f32; 4],
    /// Start and end of 1.21.11's second fog, and 1 when there is one.
    edge: [f32; 4],
}

pub const VANILLA_HURT_FLASH: f32 = 0.3;

impl FogUniform {
    pub fn new(color: [f32; 3], eye: Vec3, start: f32, end: f32) -> Self {
        Self {
            color_end: [color[0], color[1], color[2], end],
            eye_start: [eye.x, eye.y, eye.z, start],
            hit: [1.0, 0.0, 0.0, 1.0],
            edge: [0.0; 4],
        }
    }

    /// This fog for positions that are relative to the eye already (the hand's).
    pub fn in_view_space(mut self) -> Self {
        self.eye_start = [0.0, 0.0, 0.0, self.eye_start[3]];
        self
    }

    pub fn with_edge(mut self, [start, end]: [f32; 2]) -> Self {
        self.edge = [start, end, 1.0, 0.0];
        self
    }

    pub fn with_hit(mut self, rgb: [f32; 3], strength: f32) -> Self {
        self.hit = [rgb[0], rgb[1], rgb[2], strength / VANILLA_HURT_FLASH];
        self
    }

    pub fn exponential(color: [f32; 3], eye: Vec3, density: f32) -> Self {
        Self::new(color, eye, -1.0, density)
    }

    pub fn disabled() -> Self {
        Self::new([0.0; 3], Vec3::ZERO, 1.0e9, 2.0e9)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shader that reads [`FogUniform`] has all four of its vectors, one after the other. A
    /// shader without the last would read whatever follows 16 bytes too early, and one that knows
    /// only the first fog would take a start below zero for 1.8.9's exponential fog. So does every
    /// function that works out the first fog without the second.
    #[test]
    fn every_shader_knows_both_fogs() {
        fn shaders(dir: &std::path::Path, found: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    shaders(&path, found);
                } else if path.extension().is_some_and(|kind| kind == "wgsl") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    found.push((path.display().to_string(), text));
                }
            }
        }
        let mut found = Vec::new();
        let sources = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        shaders(&sources, &mut found);
        let mut readers = 0;
        for (path, text) in &found {
            let lines: Vec<&str> = text.lines().map(str::trim).collect();
            let field = |at: usize, name: &str| {
                let of = |prefix: &str| format!("{prefix}{name}: vec4<f32>,");
                lines
                    .get(at)
                    .is_some_and(|line| *line == of("") || *line == of("fog_"))
            };
            for at in (0..lines.len()).filter(|&at| field(at, "color_end")) {
                readers += 1;
                for (after, name) in ["eye_start", "hit", "edge"].into_iter().enumerate() {
                    assert!(field(at + 1 + after, name), "{path}: no {name}");
                }
            }
        }
        assert!(readers >= 8, "{readers} shaders read the fog");
        let mut functions = 0;
        for (path, text) in &found {
            for body in text.split("\nfn ").skip(1) {
                let name = body.split('(').next().unwrap();
                // How far away the first fog ends, or the share of that fog alone.
                let first = body.contains("color_end.w") || body.contains("fog_factor(length");
                if name != "fog_factor" && first {
                    functions += 1;
                    assert!(body.contains("edge."), "{path}: {name} draws one fog only");
                }
            }
        }
        assert!(functions >= 9, "{functions} functions work out the fog");
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn the_1_21_11_stars_follow_the_timeline() {
        assert_eq!(timeline_star_brightness(6000.0), 0.0);
        assert_eq!(timeline_star_brightness(18000.0), 0.5);
        assert!(close(timeline_star_brightness(12729.0), 0.258));
        assert!(close(timeline_star_brightness(13228.0 + 24000.0), 0.5));
        assert!(close(timeline_star_brightness(0.0), 0.0546));
    }

    #[test]
    fn noon_is_angle_zero_and_midnight_is_half() {
        assert!(close(celestial_angle(6000.0), 0.0));
        assert!(close(celestial_angle(18000.0), 0.5));
    }

    #[test]
    fn partial_ticks_move_the_angle() {
        assert!(celestial_angle(6000.5) > celestial_angle(6000.0));
        assert!(close(celestial_angle(30000.0), celestial_angle(6000.0)));
    }

    #[test]
    fn brightness_follows_the_day() {
        assert_eq!(brightness(celestial_angle(6000.0)), 1.0);
        assert_eq!(brightness(celestial_angle(18000.0)), 0.0);
        let dusk = brightness(celestial_angle(12000.0));
        assert!(dusk > 0.0 && dusk < 1.0);
    }

    #[test]
    fn sun_brightness_is_full_by_day_and_one_fifth_at_night() {
        assert!(close(sun_brightness(celestial_angle(6000.0)), 1.0));
        assert!(close(sun_brightness(celestial_angle(18000.0)), 0.2));
        let dusk = sun_brightness(celestial_angle(12500.0));
        assert!(dusk > 0.2 && dusk < 1.0);
    }

    #[test]
    fn stars_only_show_at_night() {
        assert_eq!(star_brightness(celestial_angle(6000.0)), 0.0);
        assert!(close(star_brightness(celestial_angle(18000.0)), 0.5));
    }

    #[test]
    fn plains_sky_is_light_blue() {
        let [r, g, b] = biome_sky_color(PLAINS_TEMPERATURE);
        assert!(close(b, 1.0));
        assert!((0.45..0.5).contains(&r), "{r}");
        assert!((0.63..0.68).contains(&g), "{g}");
    }

    #[test]
    fn hsb_primaries() {
        assert_eq!(hsb(0.0, 1.0, 1.0), [1.0, 0.0, 0.0]);
        assert!(close(hsb(1.0 / 3.0, 1.0, 1.0)[1], 1.0));
        assert!(close(hsb(2.0 / 3.0, 1.0, 1.0)[2], 1.0));
        assert_eq!(hsb(0.5, 0.0, 0.7), [0.7, 0.7, 0.7]);
    }

    #[test]
    fn fog_at_night_is_nearly_black() {
        let angle = celestial_angle(18000.0);
        let sky = sky_color(angle, PLAINS_TEMPERATURE);
        assert_eq!(sky, [0.0, 0.0, 0.0]);
        let fog = fog_color(angle, sky, 8);
        assert!(fog.iter().all(|&c| c < 0.1), "{fog:?}");
    }

    #[test]
    fn fog_at_noon_with_max_distance_is_the_base_colour() {
        let angle = celestial_angle(6000.0);
        let sky = sky_color(angle, PLAINS_TEMPERATURE);
        let fog = fog_color(angle, sky, 32);
        assert!(close(fog[0], FOG_BASE[0]) && close(fog[2], FOG_BASE[2]));
    }

    #[test]
    fn short_distance_pulls_fog_toward_the_sky() {
        let angle = celestial_angle(6000.0);
        let sky = sky_color(angle, PLAINS_TEMPERATURE);
        let near = fog_color(angle, sky, 2);
        assert!(near[0] < FOG_BASE[0]);
    }

    #[test]
    fn glow_shows_only_near_the_horizon() {
        assert!(horizon_glow(celestial_angle(6000.0)).is_none());
        assert!(horizon_glow(celestial_angle(18000.0)).is_none());
        let sunset = horizon_glow(celestial_angle(12000.0)).unwrap();
        assert!(!sunset.east);
        let sunrise = horizon_glow(celestial_angle(23000.0)).unwrap();
        assert!(sunrise.east);
        assert!(sunset.alpha > 0.0 && sunset.alpha <= 1.0);
    }

    #[test]
    fn moon_phase_cycles_every_eight_days() {
        assert_eq!(moon_phase(0.0), 0);
        assert_eq!(moon_phase(24000.0 * 3.0 + 5.0), 3);
        assert_eq!(moon_phase(24000.0 * 8.0), 0);
    }

    #[test]
    fn negative_time_freezes_the_clock() {
        let mut clock = DayClock::default();
        clock.set(-13000);
        clock.advance(10.0);
        assert_eq!(clock.time(), 13000.0);
        clock.set(1000);
        clock.advance(1.0);
        assert_eq!(clock.time(), 1020.0);
    }

    #[test]
    fn the_nether_has_a_fixed_red_fog() {
        let env = Environment::new(
            SkyState {
                time: 6000.0,
                dimension: Dimension::Nether,
                ..SkyState::default()
            },
            Some(8),
        );
        assert_eq!(env.fog, NETHER_FOG);
        assert_eq!(env.far, 128.0);
    }

    fn thick_fog_range(dimension: Dimension, chunks: u32) -> (f32, f32) {
        let env = Environment::new(
            SkyState {
                dimension,
                ..SkyState::default()
            },
            Some(chunks),
        );
        let FogShape::Linear { start, end } = env.shape else {
            panic!("expected linear fog");
        };
        (start, end)
    }

    #[test]
    fn the_nether_and_end_fog_starts_close_and_ends_at_half_the_view() {
        for dimension in [Dimension::Nether, Dimension::End] {
            let (start, end) = thick_fog_range(dimension, 12);
            assert!((start - 9.6).abs() < 1e-4 && end == 96.0, "{start} {end}");
            let (start, end) = thick_fog_range(dimension, 8);
            assert!((start - 6.4).abs() < 1e-4 && end == 64.0, "{start} {end}");
            let (_, end) = thick_fog_range(dimension, 32);
            assert_eq!(end, 96.0);
        }
    }

    #[test]
    fn the_overworld_keeps_the_distance_fog() {
        let env = Environment::new(SkyState::default(), Some(12));
        assert_eq!(env.shape, FogShape::Distance);
    }

    fn medium(medium: Medium) -> SkyState {
        SkyState {
            medium,
            ..SkyState::default()
        }
    }

    #[test]
    fn the_sky_colour_follows_the_biome_temperature() {
        let cold = Environment::new(
            SkyState {
                temperature: -0.5,
                ..SkyState::default()
            },
            Some(8),
        );
        let hot = Environment::new(
            SkyState {
                temperature: 2.0,
                ..SkyState::default()
            },
            Some(8),
        );
        let plains = Environment::new(SkyState::default(), Some(8));
        assert_eq!(plains.sky, sky_color(celestial_angle(6000.0), 0.8));
        assert!(cold.sky != hot.sky && cold.sky != plains.sky);
        assert!(close(cold.sky[2], 1.0) && close(hot.sky[2], 1.0));
        assert!(cold.sky[0] > hot.sky[0]);
    }

    #[test]
    fn hit_colour_is_scaled_from_the_vanilla_flash_strength() {
        let base = FogUniform::new([0.0; 3], Vec3::ZERO, 1.0, 2.0);
        assert_eq!(base.hit, [1.0, 0.0, 0.0, 1.0]);
        let tinted = base.with_hit([0.0, 0.5, 1.0], VANILLA_HURT_FLASH / 2.0);
        assert_eq!(tinted.hit, [0.0, 0.5, 1.0, 0.5]);
        assert_eq!(tinted.color_end, base.color_end);
    }

    #[test]
    fn water_fog_is_dark_blue_and_short() {
        let env = Environment::new(medium(Medium::Water), Some(12));
        assert_eq!(env.fog, [0.02, 0.02, 0.2]);
        assert_eq!(env.shape, FogShape::Exponential(0.1));
        assert!(env.far <= FLUID_SKY_RANGE);
        assert_eq!(env.body_alpha(), 0.0);
        let uniform = env.fog_uniform(Vec3::ZERO);
        assert_eq!(bytemuck::bytes_of(&uniform).len(), 64);
        assert_eq!(uniform.eye_start[3], -1.0);
        assert_eq!(uniform.color_end[3], 0.1);
    }

    #[test]
    fn respiration_and_water_breathing_thin_the_water_fog() {
        assert_eq!(fluid_fog_density(Medium::Water, 0, false), Some(0.1));
        let one = fluid_fog_density(Medium::Water, 1, false).unwrap();
        let three = fluid_fog_density(Medium::Water, 3, false).unwrap();
        assert!(close(one, 0.07) && close(three, 0.01));
        assert_eq!(fluid_fog_density(Medium::Water, 0, true), Some(0.01));
        assert_eq!(fluid_fog_density(Medium::Lava, 3, true), Some(2.0));
        assert_eq!(fluid_fog_density(Medium::Air, 0, false), None);
        let plain = Environment::new(medium(Medium::Water), Some(12));
        let deep = Environment::new(
            SkyState {
                respiration: 3,
                ..medium(Medium::Water)
            },
            Some(12),
        );
        assert!(deep.fog[2] > plain.fog[2]);
    }

    #[test]
    fn lava_fog_is_orange_and_very_dense() {
        let env = Environment::new(medium(Medium::Lava), Some(12));
        assert_eq!(env.fog, [0.6, 0.1, 0.0]);
        assert_eq!(env.shape, FogShape::Exponential(2.0));
    }

    #[test]
    fn lava_fog_works_in_the_nether_too() {
        let env = Environment::new(
            SkyState {
                dimension: Dimension::Nether,
                ..medium(Medium::Lava)
            },
            Some(12),
        );
        assert_eq!(env.fog, [0.6, 0.1, 0.0]);
    }

    #[test]
    fn blindness_pulls_the_fog_in_to_five_blocks_and_fades_out() {
        let blind = |blindness| {
            Environment::new(
                SkyState {
                    blindness,
                    ..SkyState::default()
                },
                Some(12),
            )
        };
        let full = blind(100);
        assert_eq!(full.fog, [0.0; 3]);
        assert_eq!(
            full.shape,
            FogShape::Linear {
                start: 1.25,
                end: 5.0
            }
        );
        let fading = blind(10);
        let FogShape::Linear { end, .. } = fading.shape else {
            panic!("blindness uses linear fog");
        };
        assert!(close(end, 5.0 + (192.0 - 5.0) * 0.5));
        assert!(fading.fog[2] > 0.0);
        assert_eq!(blind(0).shape, FogShape::Distance);
    }

    #[test]
    fn eye_light_dims_the_water_fog_at_night() {
        let night = Environment::new(
            SkyState {
                fog_brightness: eye_fog_target(light_brightness(4, 0.0), 8),
                ..medium(Medium::Water)
            },
            Some(8),
        );
        assert!(night.fog[2] < 0.2 * 0.5, "{:?}", night.fog);
        assert_eq!(night.sky, night.fog);
        assert_eq!(
            skylight_subtracted(celestial_angle(6000.0), WeatherView::default()),
            0
        );
        assert_eq!(
            skylight_subtracted(celestial_angle(18000.0), WeatherView::default()),
            11
        );
        let mut eye = EyeFog::default();
        for _ in 0..40 {
            eye.advance(0.05, 0.0);
        }
        assert!(eye.value() < 0.2);
    }

    #[test]
    fn water_breathing_lifts_the_water_fog_colour() {
        let env = Environment::new(
            SkyState {
                water_breathing: true,
                ..medium(Medium::Water)
            },
            Some(12),
        );
        assert!(close(env.fog[0], 0.62) && close(env.fog[2], 0.8));
    }

    #[test]
    fn a_flat_world_has_no_void_fog_on_the_classic_surface() {
        let at = |flat| {
            Environment::new(
                SkyState {
                    eye_y: 4.0,
                    flat,
                    ..SkyState::default()
                },
                Some(4),
            )
        };
        let high = Environment::new(SkyState::default(), Some(4));
        assert_eq!(at(true).fog, high.fog);
        assert!(at(false).fog[2] < high.fog[2] * 0.02);
    }

    #[test]
    fn the_void_plane_lies_at_the_horizon_height_below_the_camera() {
        let drop = |camera_y, flat| {
            Environment::new(
                SkyState {
                    camera_y,
                    flat,
                    ..SkyState::default()
                },
                Some(8),
            )
            .void_drop
        };
        assert!((drop(5.62, true) - 5.62).abs() < 1e-5);
        assert!((drop(70.0, false) - 7.0).abs() < 1e-5);
        assert_eq!(drop(40.0, false), 0.0);
    }

    #[test]
    fn fog_darkens_near_the_void_and_glows_toward_the_sunset() {
        let deep = Environment::new(
            SkyState {
                eye_y: 8.0,
                ..SkyState::default()
            },
            Some(12),
        );
        let high = Environment::new(SkyState::default(), Some(12));
        assert!(deep.fog[2] < high.fog[2] * 0.1);
        let sunset = |look| {
            Environment::new(
                SkyState {
                    time: 12000.0,
                    look,
                    ..SkyState::default()
                },
                Some(12),
            )
        };
        let west = sunset([-1.0, 0.0, 0.0]);
        let east = sunset([1.0, 0.0, 0.0]);
        assert!(west.fog[0] > east.fog[0]);
    }

    #[test]
    fn open_air_keeps_the_distance_fog() {
        let env = Environment::new(SkyState::default(), Some(12));
        assert_eq!(env.shape, FogShape::Distance);
        assert_eq!(env.body_alpha(), 1.0);
        let uniform = env.fog_uniform(Vec3::ZERO);
        assert_eq!(uniform.eye_start[3], env.far * FOG_START_FRACTION);
    }

    #[test]
    fn torch_flicker_stays_small_and_decays() {
        let mut flicker = TorchFlicker::new(7);
        let mut peak = 0.0f32;
        for _ in 0..2000 {
            flicker.tick();
            peak = peak.max(flicker.value().abs());
        }
        assert!(peak > 0.0 && peak < 1.0, "{peak}");
        let mut a = TorchFlicker::new(7);
        let mut b = TorchFlicker::new(7);
        a.advance(0.2);
        for _ in 0..4 {
            b.tick();
        }
        assert_eq!(a.value(), b.value());
    }

    #[test]
    fn torch_flicker_scales_block_light_only() {
        let steady = Lighting::FULL;
        let bright = Lighting {
            flicker: 2.0,
            ..Lighting::FULL
        };
        assert_eq!(steady.light(15, 0), bright.light(15, 0));
        assert!(bright.light(0, 10)[0] > steady.light(0, 10)[0]);
    }

    #[test]
    fn the_end_lightmap_lifts_darkness_to_a_fixed_blue_green() {
        let end = Lighting {
            end: true,
            ..Lighting::FULL
        };
        let dark = end.light(0, 0);
        let normal = Lighting::FULL.light(0, 0);
        assert!(
            dark.iter().zip(normal).all(|(e, n)| *e > n + 0.1),
            "{dark:?}"
        );
        assert!(dark[1] > dark[0] && dark[1] > dark[2]);
        let lit = end.light(15, 0);
        assert!(lit.iter().all(|c| *c > 0.95), "{lit:?}");
    }

    #[test]
    fn dimension_ids() {
        assert_eq!(Dimension::from_id(-1), Dimension::Nether);
        assert_eq!(Dimension::from_id(0), Dimension::Overworld);
        assert_eq!(Dimension::from_id(1), Dimension::End);
    }

    fn storm(rain: f32, thunder: f32, flash: f32) -> WeatherView {
        WeatherView {
            rain,
            thunder,
            flash,
            ..WeatherView::default()
        }
    }

    #[test]
    fn clear_weather_changes_nothing() {
        let angle = celestial_angle(6000.0);
        let calm = WeatherView::default();
        assert!(calm.is_calm());
        assert!(close(
            weathered_sun_brightness(angle, calm),
            sun_brightness(angle)
        ));
        let sky = sky_color(angle, PLAINS_TEMPERATURE);
        assert_eq!(weathered_sky_color(sky, calm), sky);
        assert_eq!(weathered_fog_color(sky, calm), sky);
        assert_eq!(sky_body_alpha(calm), 1.0);
    }

    #[test]
    fn rain_and_thunder_scale_the_sun_by_five_sixteenths() {
        let noon = celestial_angle(6000.0);
        assert!(close(
            weathered_sun_brightness(noon, storm(1.0, 0.0, 0.0)),
            0.6875 * 0.8 + 0.2
        ));
        assert!(close(
            weathered_sun_brightness(noon, storm(1.0, 1.0, 0.0)),
            0.6875 * 0.6875 * 0.8 + 0.2
        ));
        assert!(close(
            weathered_sun_brightness(noon, storm(0.5, 0.0, 0.0)),
            (1.0 - 5.0 / 32.0) * 0.8 + 0.2
        ));
        let night = celestial_angle(18000.0);
        assert!(close(
            weathered_sun_brightness(night, storm(1.0, 1.0, 0.0)),
            0.2
        ));
    }

    #[test]
    fn a_lightning_flash_lights_the_world_fully() {
        let night = celestial_angle(18000.0);
        assert_eq!(weathered_sun_brightness(night, storm(1.0, 1.0, 0.3)), 1.0);
    }

    #[test]
    fn rain_pulls_the_sky_toward_a_dark_gray() {
        let sky = [0.5, 0.7, 1.0];
        let gray = luminance(sky) * 0.6;
        let wet = weathered_sky_color(sky, storm(1.0, 0.0, 0.0));
        for i in 0..3 {
            assert!(close(wet[i], sky[i] * 0.25 + gray * 0.75));
        }
        let half = weathered_sky_color(sky, storm(0.5, 0.0, 0.0));
        assert!(close(half[2], 1.0 * 0.625 + gray * 0.375));
        assert!(wet[2] < half[2] && half[2] < sky[2]);
    }

    #[test]
    fn thunder_darkens_the_sky_further() {
        let sky = [0.5, 0.7, 1.0];
        let wet = weathered_sky_color(sky, storm(1.0, 0.0, 0.0));
        let thunder = weathered_sky_color(sky, storm(1.0, 1.0, 0.0));
        assert!(thunder.iter().zip(wet).all(|(t, w)| *t < w));
        let gray = luminance(wet) * 0.2;
        assert!(close(thunder[0], wet[0] * 0.25 + gray * 0.75));
    }

    #[test]
    fn a_1_21_11_storm_ends_where_the_old_one_does_and_comes_later() {
        let sky = [0.5, 0.7, 1.0];
        for (rain, thunder) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (1.0, 1.0)] {
            let weather = storm(rain, thunder, 0.0);
            let pairs = [
                (
                    modern_storm_sky(sky, weather),
                    weathered_sky_color(sky, weather),
                ),
                (
                    modern_storm_fog(sky, weather),
                    weathered_fog_color(sky, weather),
                ),
            ];
            for (new, old) in pairs {
                for i in 0..3 {
                    assert!(
                        (new[i] - old[i]).abs() < 0.02,
                        "{rain} {thunder}: {new:?} {old:?}"
                    );
                }
            }
        }
        let early = storm(1.0, 0.3, 0.0);
        assert!(modern_storm_fog(sky, early)[0] > weathered_fog_color(sky, early)[0] * 1.15);
    }

    #[test]
    fn a_flash_blends_the_sky_toward_a_pale_blue() {
        let night = [0.0, 0.0, 0.0];
        let lit = weathered_sky_color(night, storm(0.0, 0.0, 1.0));
        assert!(close(lit[0], 0.8 * 0.45) && close(lit[2], 0.45));
        let half = weathered_sky_color(night, storm(0.0, 0.0, 0.5));
        assert!(close(half[2], 0.225));
    }

    #[test]
    fn rain_and_thunder_dim_the_fog() {
        let fog = [0.8, 0.8, 0.8];
        let rain = weathered_fog_color(fog, storm(1.0, 0.0, 0.0));
        assert!(close(rain[0], 0.4) && close(rain[1], 0.4) && close(rain[2], 0.48));
        let both = weathered_fog_color(fog, storm(1.0, 1.0, 0.0));
        assert!(close(both[0], 0.2) && close(both[2], 0.24));
    }

    #[test]
    fn rain_hides_the_sun_moon_and_stars() {
        assert!(close(sky_body_alpha(storm(0.25, 0.0, 0.0)), 0.75));
        assert_eq!(sky_body_alpha(storm(1.0, 0.0, 0.0)), 0.0);
    }

    #[test]
    fn weather_is_clamped_and_skips_other_dimensions() {
        let wild = storm(3.0, -1.0, 2.0).clamped();
        assert_eq!((wild.rain, wild.thunder, wild.flash), (1.0, 0.0, 1.0));
        let state = SkyState {
            time: 6000.0,
            dimension: Dimension::Nether,
            ..SkyState::default()
        };
        let env = Environment::with_weather(state, Some(8), storm(1.0, 1.0, 1.0));
        assert_eq!(env.fog, NETHER_FOG);
        assert!(env.weather.is_calm());
        let overworld =
            Environment::with_weather(SkyState::default(), Some(8), storm(1.0, 0.0, 0.0));
        let clear = Environment::new(SkyState::default(), Some(8));
        assert!(overworld.sky[2] < clear.sky[2]);
        assert!(overworld.fog[0] < clear.fog[0]);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting {
    pub sun: f32,
    pub gamma: f32,
    pub ambient: f32,
    pub flicker: f32,
    pub end: bool,
    pub night_vision: f32,
    /// The sky light's colour in the 1.21.11 light map; `None` is the 1.8.9 light map, which folds
    /// the time and the weather into `sun`.
    pub sky_light: Option<[f32; 3]>,
    /// What 1.21.11's Darkness takes from the light and from the brightness option.
    pub dimming: [f32; 2],
}

const END_LIGHT: [f32; 3] = [0.22, 0.28, 0.25];
/// The hue of the End's ambient light, measured in the real client's light map.
const END_AMBIENT: [f32; 3] = [1.001, 1.132, 1.012];
const FLICKER_DECAY: f32 = 0.9;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TorchFlicker {
    value: f32,
    pending: f64,
    state: u64,
}

impl TorchFlicker {
    pub fn new(seed: u64) -> Self {
        Self {
            value: 0.0,
            pending: 0.0,
            state: seed | 1,
        }
    }

    fn unit(&mut self) -> f32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn tick(&mut self) {
        let (a, b, c, d) = (self.unit(), self.unit(), self.unit(), self.unit());
        self.value += (a - b) * c * d;
        self.value *= FLICKER_DECAY;
    }

    pub fn advance(&mut self, seconds: f32) {
        self.pending = (self.pending + f64::from(seconds) * TICKS_PER_SECOND).min(4.0);
        while self.pending >= 1.0 {
            self.pending -= 1.0;
            self.tick();
        }
    }

    pub fn value(&self) -> f32 {
        self.value
    }
}

pub fn night_vision_scale(color: [f32; 3], strength: f32) -> [f32; 3] {
    if strength <= 0.0 {
        return color;
    }
    let peak = color[0].max(color[1]).max(color[2]);
    if peak <= 0.0 {
        return color;
    }
    let scale = 1.0 / peak;
    color.map(|c| c * (1.0 - strength) + c * scale * strength)
}

pub fn night_vision_strength(ticks: i32, partial: f32) -> f32 {
    if ticks <= 0 {
        0.0
    } else if ticks > 200 {
        1.0
    } else {
        0.7 + ((ticks as f32 - partial) * PI * 0.2).sin() * 0.3
    }
}

/// The light on an entity: its color as Mako draws it, and the levels a shader pack gets instead, from 0 to 15.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    pub rgb: [f32; 3],
    pub block: u8,
    pub sky: u8,
}

impl Lamp {
    pub const FULL: Self = Self {
        rgb: [1.0; 3],
        block: 15,
        sky: 15,
    };
}

/// A color with no known levels counts as full light for shader packs.
impl From<[f32; 3]> for Lamp {
    fn from(rgb: [f32; 3]) -> Self {
        Self { rgb, ..Self::FULL }
    }
}

impl Lighting {
    pub const FULL: Self = Self {
        sun: 1.0,
        gamma: 0.0,
        ambient: 0.0,
        flicker: 0.0,
        end: false,
        night_vision: 0.0,
        sky_light: None,
        dimming: [0.0; 2],
    };

    fn level(&self, level: f32) -> f32 {
        let b = level.clamp(0.0, 15.0) / 15.0;
        (b / (4.0 - 3.0 * b)) * (1.0 - self.ambient) + self.ambient
    }

    /// The light of a cell as the 1.21.11 entity pass takes it: the brightness against full
    /// daylight, so that noon keeps a texture's own colours, and the colour of the light over it.
    pub fn against_day(&self, sky: u8, block: u8) -> (f32, [f32; 3]) {
        let day = Self {
            sun: 1.0,
            flicker: 0.0,
            night_vision: 0.0,
            sky_light: self.sky_light.map(|_| [1.0; 3]),
            ambient: 0.0,
            end: false,
            dimming: [0.0; 2],
            ..*self
        };
        let full = day.light(15, 0)[1].max(f32::EPSILON);
        let rgb = self.light(sky, block).map(|c| (c / full).clamp(0.0, 1.0));
        let peak = rgb[0].max(rgb[1]).max(rgb[2]);
        if peak <= f32::EPSILON {
            return (0.0, [1.0; 3]);
        }
        (peak, rgb.map(|c| c / peak))
    }

    pub fn at(&self, world: &mako_world::World, point: glam::Vec3) -> Lamp {
        let (sky, block) = world.entity_light(
            point.x.floor() as i32,
            point.y.floor() as i32,
            point.z.floor() as i32,
        );
        Lamp {
            rgb: self.light(sky, block),
            block,
            sky,
        }
    }

    pub fn light(&self, sky: u8, block: u8) -> [f32; 3] {
        if let Some(color) = self.sky_light {
            return self.modern_light(color, sky, block);
        }
        let s = self.level(f32::from(sky)) * (self.sun * 0.95 + 0.05);
        let s_rg = s * (self.sun * 0.65 + 0.35);
        let warm = torch_color(self.level(f32::from(block)) * (self.flicker * 0.1 + 1.5));
        let base = [s_rg + warm[0], s_rg + warm[1], s + warm[2]];
        let mut mixed = [0.0; 3];
        for ((out, v), end) in mixed.iter_mut().zip(base).zip(END_LIGHT) {
            let mut c = v * 0.96 + 0.03;
            if self.end {
                c = (end + c.clamp(0.0, 1.0) * 0.75).clamp(0.0, 1.0);
            }
            *out = c;
        }
        let mixed = night_vision_scale(mixed, self.night_vision);
        let mut out = [0.0; 3];
        for (out, c) in out.iter_mut().zip(mixed) {
            let c = c.clamp(0.0, 1.0);
            let inv = 1.0 - c;
            let boosted = 1.0 - inv * inv * inv * inv;
            let c = c + (boosted - c) * self.gamma;
            *out = (c * 0.96 + 0.03).clamp(0.0, 1.0);
        }
        out
    }

    /// The 1.21.11 light map, as `modern_lightmap` in the shaders.
    fn modern_light(&self, sky_color: [f32; 3], sky: u8, block: u8) -> [f32; 3] {
        let torch = torch_color(light_brightness(block, 0.0) * (self.flicker * 0.1 + 1.5));
        let from_sky = light_brightness(sky, 0.0);
        let ambient = if self.end { END_AMBIENT } else { [1.0; 3] };
        let lit = [0, 1, 2].map(|i| {
            let light = torch[i] + from_sky * sky_color[i];
            let light = light + (ambient[i] - light) * self.ambient;
            (light * 0.96 + 0.03).clamp(0.0, 1.0)
        });
        let lit =
            night_vision_scale(lit, self.night_vision).map(|c| (c - self.dimming[0]).max(0.0));
        let peak = lit[0].max(lit[1]).max(lit[2]);
        if peak <= 0.0 {
            return [0.0; 3];
        }
        let dark = 1.0 - peak;
        let lift = (1.0 - dark * dark * dark * dark) / peak;
        let gamma = (self.gamma - self.dimming[1]).max(0.0);
        lit.map(|c| {
            let c = c + (c * lift - c) * gamma;
            (c * 0.96 + 0.03).clamp(0.0, 1.0)
        })
    }
}

fn torch_color(b: f32) -> [f32; 3] {
    [
        b,
        b * ((b * 0.6 + 0.4) * 0.6 + 0.4),
        b * (b * b * 0.6 + 0.4),
    ]
}

#[cfg(test)]
mod lighting_tests {
    use super::*;

    #[test]
    fn full_sky_light_by_day_is_nearly_white_and_darkness_is_dim() {
        let day = Lighting::FULL.light(15, 0);
        assert!(day.iter().all(|c| *c > 0.95), "{day:?}");
        let dark = Lighting::FULL.light(0, 0);
        assert!(dark.iter().all(|c| (*c - 0.0588).abs() < 0.01), "{dark:?}");
    }

    /// Ratios measured on the real client: stone lit by block light 8 at noon with night vision
    /// and brightness 50 %, against the same stone without the torch.
    #[test]
    fn night_vision_keeps_the_torch_hue_where_day_light_overflows() {
        let seeing = Lighting {
            night_vision: 1.0,
            gamma: 0.5,
            ..Lighting::FULL
        };
        let (plain, lit) = (seeing.light(15, 0), seeing.light(15, 8));
        for (channel, measured) in [1.0, 0.972, 0.939].into_iter().enumerate() {
            let ratio = lit[channel] / plain[channel];
            assert!((ratio - measured).abs() < 0.006, "{channel}: {ratio}");
        }
        let unaided = Lighting {
            night_vision: 0.0,
            ..seeing
        };
        let lit = unaided.light(15, 8);
        assert!(lit[0] == lit[1] && lit[1] == lit[2], "{lit:?}");
    }

    #[test]
    fn night_dims_sky_light_but_torches_stay_warm() {
        let night = Lighting {
            sun: 0.2,
            ..Lighting::FULL
        };
        let sky = night.light(15, 0);
        assert!(sky[2] < 0.5);
        let torch = night.light(0, 14);
        assert!(torch[0] >= torch[2]);
        assert!(torch[0] > sky[0]);
    }

    /// 8 bit values of white concrete in the real client, with the fog in front taken off
    /// (runs 52115891816 and 52117819062): sky level, block level, colour.
    #[test]
    fn the_modern_light_map_is_the_real_clients() {
        let night = [0.24 * 122.0 / 255.0, 0.24 * 122.0 / 255.0, 0.24];
        let map = |sky_light, gamma, ambient, end, night_vision| Lighting {
            sky_light: Some(sky_light),
            gamma,
            ambient,
            end,
            night_vision,
            ..Lighting::FULL
        };
        // The torch flicker of each frame, fitted together with the rest.
        let check = |map: Lighting, flicker: f32, cells: &[(u8, u8, [f32; 3])]| {
            let map = Lighting { flicker, ..map };
            for (sky, block, real) in cells {
                let ours = map.light(*sky, *block).map(|c| c * 255.0);
                for (o, r) in ours.iter().zip(real) {
                    assert!((o - r).abs() < 3.0, "{sky} {block}: {ours:?} {real:?}");
                }
            }
        };
        check(
            map(night, 0.5, 0.0, false, 0.0),
            0.23,
            &[
                (0, 0, [26.0, 26.0, 26.5]),
                (15, 0, [70.5, 70.5, 124.5]),
                (0, 6, [119.0, 92.5, 64.0]),
                (0, 12, [223.0, 204.5, 170.0]),
                (0, 15, [252.4, 252.4, 252.4]),
            ],
        );
        check(
            map(night, 0.0, 0.0, false, 0.0),
            -0.3,
            &[(15, 0, [42.5, 42.5, 71.5]), (0, 12, [188.0, 172.5, 141.0])],
        );
        check(
            map([0.0; 3], 0.5, 0.25, true, 0.0),
            -0.18,
            &[
                (0, 0, [125.0, 137.0, 126.0]),
                (0, 8, [187.5, 177.0, 143.5]),
                (0, 12, [230.0, 225.5, 191.5]),
            ],
        );
        check(
            map([0.0; 3], 0.5, 0.25, true, 1.0),
            -0.06,
            &[(0, 0, [228.0, 252.4, 230.0])],
        );
        check(
            map(night, 0.5, 0.0, false, 1.0),
            0.2,
            &[(15, 0, [139.0, 139.0, 252.4])],
        );
    }

    #[test]
    fn a_block_entity_is_dim_at_night_and_warm_by_a_torch() {
        let night = Lighting {
            sky_light: Some([0.115, 0.115, 0.24]),
            gamma: 0.5,
            ..Lighting::FULL
        };
        let (moon, blue) = night.against_day(15, 0);
        assert!((0.45..0.55).contains(&moon), "{moon}");
        assert!(blue[0] < 0.6 && blue[2] == 1.0);
        let (torch, warm) = night.against_day(0, 8);
        assert!(torch < 0.65 && warm[0] == 1.0 && warm[2] < 0.6);
        let day = Lighting {
            sky_light: Some([1.0; 3]),
            ..night
        };
        assert_eq!(day.against_day(15, 0), (1.0, [1.0; 3]));
    }

    /// The ground takes the pulse of Darkness from its light map; what stands on it has to lose as
    /// much, or it would shine out of the dark.
    #[test]
    fn what_stands_on_the_ground_darkens_with_it_in_a_pulse_of_darkness() {
        for (color, sky, block) in [([1.0; 3], 15, 0), ([0.115, 0.115, 0.24], 0, 12)] {
            let calm = Lighting {
                sky_light: Some(color),
                gamma: 0.5,
                ..Lighting::FULL
            };
            let pulse = Lighting {
                dimming: [0.45, 0.4],
                ..calm
            };
            let ground = pulse.light(sky, block)[0] / calm.light(sky, block)[0];
            let (before, _) = calm.against_day(sky, block);
            let (now, _) = pulse.against_day(sky, block);
            assert!(ground < 0.75, "{ground}");
            assert!(
                (now / before - ground).abs() < 0.01,
                "{now} {before} {ground}"
            );
        }
    }

    #[test]
    fn an_unloaded_position_is_lit_by_full_sky_light() {
        let world = mako_world::World::new();
        let point = glam::Vec3::new(-5.5, 70.2, 900.9);
        assert_eq!(
            Lighting::FULL.at(&world, point),
            Lamp {
                rgb: Lighting::FULL.light(15, 0),
                block: 0,
                sky: 15,
            }
        );
        let night = Lighting {
            sun: 0.2,
            ..Lighting::FULL
        };
        let lamp = night.at(&world, point);
        assert_eq!(lamp.rgb, night.light(15, 0));
        assert_eq!((lamp.block, lamp.sky), (0, 15));
        assert!(lamp.rgb[2] < Lighting::FULL.at(&world, point).rgb[2]);
    }

    #[test]
    fn night_vision_lifts_the_brightest_channel_to_full() {
        let seeing = Lighting {
            sun: 0.2,
            night_vision: 1.0,
            ..Lighting::FULL
        };
        let dark = Lighting {
            sun: 0.2,
            ..Lighting::FULL
        };
        let lit = seeing.light(4, 0);
        assert!(lit[2] > dark.light(4, 0)[2]);
        assert!(lit.iter().any(|c| *c > 0.98), "{lit:?}");
        assert_eq!(night_vision_strength(0, 0.0), 0.0);
        assert_eq!(night_vision_strength(400, 0.0), 1.0);
        assert!(night_vision_strength(100, 0.5) <= 1.0);
    }

    #[test]
    fn brighter_gamma_lifts_dark_places() {
        let moody = Lighting::FULL.light(4, 0);
        let bright = Lighting {
            gamma: 1.0,
            ..Lighting::FULL
        }
        .light(4, 0);
        assert!(bright[0] > moody[0]);
    }
}

#[cfg(test)]
mod end_fog_tests {
    use super::*;

    #[test]
    fn the_end_uses_the_given_fog_colour() {
        let end = [21.0 / 255.0, 16.0 / 255.0, 21.0 / 255.0];
        let env = Environment::new(
            SkyState {
                dimension: Dimension::End,
                biome_fog: Some(end),
                biome_sky: Some(end),
                eye_y: 71.0,
                flat: true,
                ..SkyState::default()
            },
            None,
        );
        assert_eq!(env.fog, end);
        assert_eq!(env.sky, end);
    }
}
