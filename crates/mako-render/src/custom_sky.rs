use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

use glam::Vec3;
use mako_assets::Image;
use thiserror::Error;

pub const MAX_LAYERS: usize = 16;
pub const MAX_PROPERTIES_BYTES: usize = 16 * 1024;
pub const MAX_TOTAL_TEXELS: u64 = 48 * 1024 * 1024;
const MAX_LAYER_INDEX: u32 = 31;
const MAX_SOURCE_LEN: usize = 256;
const MAX_SPEED: f32 = 100.0;
const MAX_TRANSITION: f32 = 60.0;
const MAX_BUILTIN_EDGE: u32 = 1024;
pub const MAX_PICTURE_EDGE: u32 = 8192;
pub const MAX_PICTURE_TEXELS: u64 = 32 * 1024 * 1024;
const PICTURE_CUBE_EDGE: u32 = 1024;
const MIN_PICTURE_CUBE_EDGE: u32 = 64;
const PANORAMA_RATIO: f32 = 1.9;
const DOME_BOTTOM: f32 = -0.12;
const DAY_TICKS: f32 = 24_000.0;
const ROOTS: [&str; 2] = ["assets/minecraft/optifine", "assets/minecraft/mcpatcher"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    Add,
    Subtract,
    Multiply,
    Dodge,
    Burn,
    Screen,
    Replace,
    Overlay,
    Alpha,
}

impl Blend {
    pub const COUNT: usize = 9;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Add,
        Self::Subtract,
        Self::Multiply,
        Self::Dodge,
        Self::Burn,
        Self::Screen,
        Self::Replace,
        Self::Overlay,
        Self::Alpha,
    ];

    fn parse(value: &str) -> Option<Self> {
        Some(match value.to_ascii_lowercase().as_str() {
            "add" => Self::Add,
            "subtract" => Self::Subtract,
            "multiply" => Self::Multiply,
            "dodge" => Self::Dodge,
            "burn" => Self::Burn,
            "screen" => Self::Screen,
            "replace" => Self::Replace,
            "overlay" => Self::Overlay,
            "alpha" => Self::Alpha,
            _ => return None,
        })
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn state(self) -> wgpu::BlendState {
        use wgpu::{BlendComponent, BlendFactor as F, BlendOperation as O};
        let part = |src_factor, dst_factor, operation| BlendComponent {
            src_factor,
            dst_factor,
            operation,
        };
        let color = match self {
            Self::Add => part(F::SrcAlpha, F::One, O::Add),
            Self::Subtract => part(F::SrcAlpha, F::One, O::ReverseSubtract),
            Self::Multiply => part(F::Zero, F::Src, O::Add),
            Self::Dodge => part(F::Dst, F::One, O::Add),
            Self::Burn => part(F::Zero, F::OneMinusSrc, O::Add),
            Self::Screen => part(F::One, F::OneMinusSrc, O::Add),
            Self::Replace | Self::Alpha => part(F::SrcAlpha, F::OneMinusSrcAlpha, O::Add),
            Self::Overlay => part(F::Dst, F::Src, O::Add),
        };
        wgpu::BlendState {
            color,
            alpha: BlendComponent::OVER,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    start_in: f32,
    end_in: f32,
    start_out: f32,
    end_out: f32,
}

impl Fade {
    fn new(start_in: f32, end_in: f32, start_out: Option<f32>, end_out: f32) -> Option<Self> {
        let rel = |t: f32| (t - start_in).rem_euclid(DAY_TICKS);
        let (end_in_rel, end_out_rel) = (rel(end_in), rel(end_out));
        let start_out_rel = match start_out {
            Some(t) => rel(t),
            None => end_out_rel - end_in_rel,
        };
        (end_out_rel > 0.0 && end_in_rel <= start_out_rel && start_out_rel <= end_out_rel)
            .then_some(Self {
                start_in,
                end_in: end_in_rel,
                start_out: start_out_rel,
                end_out: end_out_rel,
            })
    }

    pub fn at(&self, ticks: f64) -> f32 {
        let day = (ticks.rem_euclid(f64::from(DAY_TICKS))) as f32;
        let now = (day - self.start_in).rem_euclid(DAY_TICKS);
        if now < self.end_in {
            now / self.end_in
        } else if now < self.start_out {
            1.0
        } else if now < self.end_out {
            1.0 - (now - self.start_out) / (self.end_out - self.start_out)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerProps {
    pub source: Option<String>,
    pub fade: Option<Fade>,
    pub blend: Blend,
    pub rotate: bool,
    pub speed: f32,
    pub axis: [f32; 3],
    pub transition: f32,
}

impl Default for LayerProps {
    fn default() -> Self {
        Self {
            source: None,
            fade: None,
            blend: Blend::Add,
            rotate: true,
            speed: 1.0,
            axis: [0.0, 0.0, 1.0],
            transition: 1.0,
        }
    }
}

#[derive(Debug, Error, PartialEq)]
pub enum PropsError {
    #[error("sky properties file is {0} bytes, the limit is {limit}", limit = MAX_PROPERTIES_BYTES)]
    TooLarge(usize),
    #[error("sky fade times are incomplete or out of order")]
    BadFade,
}

fn clock(value: &str) -> Option<f32> {
    let (hours, minutes) = value.trim().split_once(':')?;
    let hours: u32 = hours.trim().parse().ok()?;
    let minutes: u32 = minutes.trim().parse().ok()?;
    if hours > 24 || minutes > 59 {
        return None;
    }
    let ticks = hours as f32 * 1000.0 + minutes as f32 * 1000.0 / 60.0 - 6000.0;
    Some(ticks.rem_euclid(DAY_TICKS))
}

fn number(value: &str, max: f32) -> Option<f32> {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite() && (0.0..=max).contains(n))
}

fn axis(value: &str) -> Option<[f32; 3]> {
    let mut parts = value.split_whitespace().map(|p| p.parse::<f32>().ok());
    let (x, y, z) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() {
        return None;
    }
    let v = Vec3::new(x, y, z);
    (v.is_finite() && v.length() > 1e-4).then(|| v.normalize().to_array())
}

pub fn parse_properties(bytes: &[u8]) -> Result<LayerProps, PropsError> {
    if bytes.len() > MAX_PROPERTIES_BYTES {
        return Err(PropsError::TooLarge(bytes.len()));
    }
    let text = String::from_utf8_lossy(bytes);
    let mut props = LayerProps::default();
    let mut times: [Option<Option<f32>>; 4] = [None; 4];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some(split) = line.find(['=', ':']) else {
            continue;
        };
        let (key, value) = (line[..split].trim(), line[split + 1..].trim());
        match key {
            "source" => props.source = Some(value.to_owned()).filter(|s| !s.is_empty()),
            "startFadeIn" => times[0] = Some(clock(value)),
            "endFadeIn" => times[1] = Some(clock(value)),
            "startFadeOut" => times[2] = Some(clock(value)),
            "endFadeOut" => times[3] = Some(clock(value)),
            "blend" => props.blend = Blend::parse(value).unwrap_or(Blend::Add),
            "rotate" => props.rotate = !value.eq_ignore_ascii_case("false"),
            "speed" => props.speed = number(value, MAX_SPEED).unwrap_or(1.0),
            "axis" => props.axis = axis(value).unwrap_or([0.0, 0.0, 1.0]),
            "transition" => props.transition = number(value, MAX_TRANSITION).unwrap_or(1.0),
            _ => {}
        }
    }
    props.fade = match times {
        [None, None, None, None] => None,
        [Some(Some(a)), Some(Some(b)), out, Some(Some(d))] => {
            let out = match out {
                Some(Some(c)) => Some(c),
                Some(None) => return Err(PropsError::BadFade),
                None => None,
            };
            Some(Fade::new(a, b, out, d).ok_or(PropsError::BadFade)?)
        }
        _ => return Err(PropsError::BadFade),
    };
    Ok(props)
}

fn resolve_source(root: &str, folder: &str, index: u32, source: Option<&str>) -> Option<String> {
    let mut path = match source.map(str::trim) {
        None => format!("{folder}/sky{index}.png"),
        Some(s) if s.is_empty() || s.len() > MAX_SOURCE_LEN || s.contains(['\\', '\0']) => {
            return None;
        }
        Some(s) => {
            if let Some(rest) = s.strip_prefix("./") {
                format!("{folder}/{rest}")
            } else if let Some(rest) = s.strip_prefix("~/") {
                format!("{root}/{rest}")
            } else if let Some((space, rest)) = s.split_once(':') {
                let valid = !space.is_empty()
                    && space.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b)
                    });
                if !valid {
                    return None;
                }
                format!("assets/{space}/{rest}")
            } else if let Some(rest) = s.strip_prefix('/') {
                format!("assets/minecraft/{rest}")
            } else if !s.contains('/') {
                format!("{folder}/{s}")
            } else {
                format!("assets/minecraft/{s}")
            }
        }
    };
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    if !path.ends_with(".png") {
        path.push_str(".png");
    }
    Some(path)
}

pub fn valid_cube(image: &Image) -> bool {
    image.width > 0
        && image.width.is_multiple_of(3)
        && image.height.is_multiple_of(2)
        && image.width / 3 == image.height / 2
        && (image.width as usize)
            .checked_mul(image.height as usize)
            .and_then(|n| n.checked_mul(4))
            == Some(image.rgba.len())
}

#[derive(Debug, Clone)]
pub struct PackLayer {
    pub props: LayerProps,
    pub image: Arc<Image>,
}

pub fn load_pack_layers(mut read: impl FnMut(&str) -> Option<Vec<u8>>) -> Vec<PackLayer> {
    load_with_budget(&mut read, MAX_TOTAL_TEXELS)
}

fn load_with_budget(read: &mut impl FnMut(&str) -> Option<Vec<u8>>, budget: u64) -> Vec<PackLayer> {
    for root in ROOTS {
        let layers = load_root(root, read, budget);
        if !layers.is_empty() {
            return layers;
        }
    }
    Vec::new()
}

fn load_root(
    root: &str,
    read: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    budget: u64,
) -> Vec<PackLayer> {
    let folder = format!("{root}/sky/world0");
    let mut layers = Vec::new();
    let mut images: Vec<(String, Arc<Image>)> = Vec::new();
    let mut texels = 0u64;
    for index in 0..=MAX_LAYER_INDEX {
        if layers.len() == MAX_LAYERS || texels >= budget {
            break;
        }
        let file = format!("{folder}/sky{index}.properties");
        let Some(bytes) = read(&file) else {
            continue;
        };
        let props = match parse_properties(&bytes) {
            Ok(props) => props,
            Err(error) => {
                log::warn!("skipping custom sky layer {file}: {error}");
                continue;
            }
        };
        let Some(source) = resolve_source(root, &folder, index, props.source.as_deref()) else {
            log::warn!("skipping custom sky layer {file}: bad source path");
            continue;
        };
        let image = match images.iter().find(|(path, _)| *path == source) {
            Some((_, image)) => image.clone(),
            None => {
                let Some(bytes) = read(&source) else {
                    log::warn!("skipping custom sky layer {file}: {source} is missing");
                    continue;
                };
                let image = match mako_assets::decode_png(&bytes) {
                    Ok(image) if valid_cube(&image) => image,
                    Ok(image) => {
                        log::warn!(
                            "skipping custom sky layer {file}: {source} is {}x{}, not a 3x2 cube",
                            image.width,
                            image.height
                        );
                        continue;
                    }
                    Err(error) => {
                        log::warn!("skipping custom sky layer {file}: {error}");
                        continue;
                    }
                };
                let size = u64::from(image.width) * u64::from(image.height);
                if texels + size > budget {
                    log::warn!("skipping custom sky layer {file}: sky textures are too large");
                    continue;
                }
                texels += size;
                let image = Arc::new(image);
                images.push((source, image.clone()));
                image
            }
        };
        layers.push(PackLayer { props, image });
    }
    layers
}

pub fn approach(current: f32, target: f32, dt: f32, transition: f32) -> f32 {
    let step = dt / transition;
    if transition <= 0.0 || !step.is_finite() {
        return target;
    }
    current + (target - current).clamp(-step, step)
}

fn face_dir(face: usize, u: f32, v: f32) -> Vec3 {
    let (s, t) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
    match face {
        0 => Vec3::new(s, -1.0, t),
        1 => Vec3::new(s, 1.0, -t),
        2 => Vec3::new(-s, -t, 1.0),
        3 => Vec3::new(-1.0, -t, -s),
        4 => Vec3::new(s, -t, -1.0),
        _ => Vec3::new(1.0, -t, s),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinSky {
    Nebula,
    Sunset,
    Clean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkySource {
    Builtin(BuiltinSky),
    Pack,
    Picture,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CustomSkyLook {
    pub source: SkySource,
    pub brightness: f32,
    pub speed: f32,
    pub sun: bool,
    pub moon: bool,
    pub stars: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyPreview {
    pub rect: [u32; 4],
    pub look: CustomSkyLook,
}

fn hash(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8DA6_B343)
        ^ (y as u32).wrapping_mul(0xD816_3841)
        ^ (z as u32).wrapping_mul(0xCB1A_B31F)
        ^ seed.wrapping_mul(0x9E37_79B9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    smooth(((x - a) / (b - a)).clamp(0.0, 1.0))
}

fn noise(p: Vec3, seed: u32) -> f32 {
    let base = p.floor();
    let f = p - base;
    let (x, y, z) = (base.x as i32, base.y as i32, base.z as i32);
    let (u, v, w) = (smooth(f.x), smooth(f.y), smooth(f.z));
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let corner = |dx, dy, dz| hash(x + dx, y + dy, z + dz, seed);
    let near = lerp(
        lerp(corner(0, 0, 0), corner(1, 0, 0), u),
        lerp(corner(0, 1, 0), corner(1, 1, 0), u),
        v,
    );
    let far = lerp(
        lerp(corner(0, 0, 1), corner(1, 0, 1), u),
        lerp(corner(0, 1, 1), corner(1, 1, 1), u),
        v,
    );
    lerp(near, far, w)
}

fn fbm(p: Vec3, seed: u32) -> f32 {
    let (mut sum, mut amp, mut total, mut p) = (0.0, 1.0, 0.0, p);
    for octave in 0..5 {
        sum += noise(p, seed + octave) * amp;
        total += amp;
        amp *= 0.5;
        p *= 2.03;
    }
    sum / total
}

fn mix(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    a + (b - a) * t
}

fn stars(star: f32, rare: f32) -> f32 {
    let bright = smoothstep(1.0 - rare, 1.0, star);
    bright * bright * 1.4
}

fn nebula(dir: Vec3, star: f32) -> Vec3 {
    let band_normal = Vec3::new(0.35, 0.55, -0.76).normalize();
    let band = (1.0 - dir.dot(band_normal).abs()).powi(4);
    let base = mix(
        Vec3::new(0.008, 0.010, 0.030),
        Vec3::new(0.035, 0.030, 0.085),
        (1.0 - dir.y.abs()).powi(3),
    );
    let violet = smoothstep(0.50, 0.74, fbm(dir * 2.4, 11)) * (0.25 + 0.75 * band);
    let teal = smoothstep(0.52, 0.76, fbm(dir * 3.2 + Vec3::splat(7.3), 23)) * (0.2 + 0.8 * band);
    let dust = band * band * smoothstep(0.35, 0.8, fbm(dir * 7.0, 37));
    let glow = violet * Vec3::new(0.50, 0.14, 0.62)
        + teal * Vec3::new(0.05, 0.36, 0.55)
        + dust * Vec3::new(0.42, 0.30, 0.52);
    base + glow + Vec3::splat(stars(star, 0.006 + 0.01 * band))
}

fn sunset(dir: Vec3, star: f32) -> Vec3 {
    let h = dir.y.max(0.0);
    let zenith = Vec3::new(0.08, 0.06, 0.22);
    let high = Vec3::new(0.36, 0.16, 0.44);
    let low = Vec3::new(0.97, 0.42, 0.24);
    let horizon = Vec3::new(1.0, 0.74, 0.40);
    let mut color = if h > 0.35 {
        mix(high, zenith, smoothstep(0.35, 1.0, h))
    } else if h > 0.08 {
        mix(low, high, smoothstep(0.08, 0.35, h))
    } else {
        mix(horizon, low, smoothstep(0.0, 0.08, h))
    };
    let west = (-dir.x).max(0.0);
    color += Vec3::new(0.55, 0.28, 0.08) * west.powi(6) * (1.0 - h).powi(5);
    let streak = smoothstep(
        0.56,
        0.74,
        fbm(Vec3::new(dir.x * 2.0, dir.y * 16.0, dir.z * 2.0), 5),
    ) * smoothstep(0.02, 0.1, h)
        * (1.0 - smoothstep(0.24, 0.4, h));
    color = mix(
        color,
        Vec3::new(1.0, 0.55, 0.48) * (0.65 + 0.5 * west),
        streak * 0.55,
    );
    color + Vec3::splat(stars(star, 0.004) * smoothstep(0.55, 0.9, h) * 0.6)
}

fn clean(dir: Vec3) -> Vec3 {
    let h = dir.y.max(0.0);
    mix(
        Vec3::new(0.80, 0.89, 0.97),
        Vec3::new(0.19, 0.42, 0.86),
        h.powf(0.6),
    )
}

fn builtin_color(sky: BuiltinSky, dir: Vec3, cell: [i32; 3]) -> [f32; 4] {
    let dir = dir.normalize_or(Vec3::Y);
    let star = hash(cell[0], cell[1], cell[2], 77);
    let color = match sky {
        BuiltinSky::Nebula => nebula(dir, star),
        BuiltinSky::Sunset => sunset(dir, star),
        BuiltinSky::Clean => clean(dir),
    };
    [color.x, color.y, color.z, smoothstep(-0.12, 0.02, dir.y)]
}

pub fn builtin_image(sky: BuiltinSky, edge: u32) -> Image {
    let edge = edge.clamp(1, MAX_BUILTIN_EDGE);
    let (width, height) = (edge * 3, edge * 2);
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    for face in 0..6 {
        let (left, top) = ((face % 3) as u32 * edge, (face / 3) as u32 * edge);
        for y in 0..edge {
            for x in 0..edge {
                let u = (x as f32 + 0.5) / edge as f32;
                let v = (y as f32 + 0.5) / edge as f32;
                let [r, g, b, a] =
                    builtin_color(sky, face_dir(face, u, v), [x as i32, y as i32, face as i32]);
                let i = ((top + y) as usize * width as usize + (left + x) as usize) * 4;
                rgba[i..i + 4].copy_from_slice(&[byte(r), byte(g), byte(b), byte(a)]);
            }
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

fn texel(image: &Image, x: u32, y: u32) -> [f32; 4] {
    let i = (y as usize * image.width as usize + x as usize) * 4;
    let p = &image.rgba[i..i + 4];
    [p[0], p[1], p[2], p[3]].map(|c| f32::from(c) / 255.0)
}

fn bilinear(image: &Image, u: f32, v: f32, wrap: bool) -> [f32; 4] {
    let (w, h) = (image.width, image.height);
    let x = u * w as f32 - 0.5;
    let y = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let column = |c: f32| {
        let c = c as i64;
        if wrap {
            c.rem_euclid(i64::from(w)) as u32
        } else {
            c.clamp(0, i64::from(w) - 1) as u32
        }
    };
    let (xa, xb) = (column(x0), column(x0 + 1.0));
    let (ya, yb) = (y0 as u32, (y0 as u32 + 1).min(h - 1));
    let (a, b, c, d) = (
        texel(image, xa, ya),
        texel(image, xb, ya),
        texel(image, xa, yb),
        texel(image, xb, yb),
    );
    std::array::from_fn(|n| {
        let top = a[n] + (b[n] - a[n]) * fx;
        let bottom = c[n] + (d[n] - c[n]) * fx;
        top + (bottom - top) * fy
    })
}

fn picture_color(image: &Image, panorama: bool, dir: Vec3) -> [f32; 4] {
    let dir = dir.normalize_or(Vec3::Y);
    let along = dir.z.atan2(dir.x) / TAU + 0.5;
    let height = dir.y.clamp(-1.0, 1.0).asin();
    if panorama {
        return bilinear(image, along, 0.5 - height / PI, true);
    }
    let across = 1.0 - (along * 2.0 - 1.0).abs();
    let up = ((height - DOME_BOTTOM) / (FRAC_PI_2 - DOME_BOTTOM)).clamp(0.0, 1.0);
    let [r, g, b, a] = bilinear(image, across, 1.0 - up, false);
    [
        r,
        g,
        b,
        a * smoothstep(DOME_BOTTOM - 0.1, DOME_BOTTOM + 0.02, height),
    ]
}

pub fn valid_picture(image: &Image) -> bool {
    image.width > 0
        && image.height > 0
        && image.width <= MAX_PICTURE_EDGE
        && image.height <= MAX_PICTURE_EDGE
        && u64::from(image.width) * u64::from(image.height) <= MAX_PICTURE_TEXELS
        && (image.width as usize)
            .checked_mul(image.height as usize)
            .and_then(|n| n.checked_mul(4))
            == Some(image.rgba.len())
}

pub fn picture_cube(image: &Image) -> Option<Image> {
    if !valid_picture(image) {
        return None;
    }
    let panorama = image.width as f32 >= image.height as f32 * PANORAMA_RATIO;
    let edge = (image.width / 4).clamp(MIN_PICTURE_CUBE_EDGE, PICTURE_CUBE_EDGE);
    let (width, height) = (edge * 3, edge * 2);
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    for face in 0..6 {
        let (left, top) = ((face % 3) as u32 * edge, (face / 3) as u32 * edge);
        for y in 0..edge {
            for x in 0..edge {
                let u = (x as f32 + 0.5) / edge as f32;
                let v = (y as f32 + 0.5) / edge as f32;
                let [r, g, b, a] = picture_color(image, panorama, face_dir(face, u, v));
                let i = ((top + y) as usize * width as usize + (left + x) as usize) * 4;
                rgba[i..i + 4].copy_from_slice(&[byte(r), byte(g), byte(b), byte(a)]);
            }
        }
    }
    Some(Image {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn cube_uv(d: Vec3) -> (usize, f32, f32) {
        let a = d.abs();
        let (face, s, t) = if a.y >= a.x && a.y >= a.z {
            if d.y < 0.0 {
                (0, d.x / a.y, d.z / a.y)
            } else {
                (1, d.x / a.y, -d.z / a.y)
            }
        } else if a.z >= a.x {
            if d.z > 0.0 {
                (2, -d.x / a.z, -d.y / a.z)
            } else {
                (4, d.x / a.z, -d.y / a.z)
            }
        } else if d.x < 0.0 {
            (3, -d.z / a.x, -d.y / a.x)
        } else {
            (5, d.z / a.x, -d.y / a.x)
        };
        (face, (s + 1.0) / 2.0, (t + 1.0) / 2.0)
    }

    fn parse(text: &str) -> LayerProps {
        parse_properties(text.as_bytes()).unwrap()
    }

    #[test]
    fn an_empty_file_gives_the_defaults() {
        assert_eq!(parse(""), LayerProps::default());
        assert_eq!(
            parse("# only a comment\n\n! another"),
            LayerProps::default()
        );
    }

    #[test]
    fn every_supported_property_is_read() {
        let props = parse(
            "source=./stars.png\nstartFadeIn=17:00\nendFadeIn=18:30\nstartFadeOut=5:00\n\
             endFadeOut=6:30\nblend=Screen\nrotate=false\nspeed=2.5\naxis=0 1 0\ntransition=3\n",
        );
        assert_eq!(props.source.as_deref(), Some("./stars.png"));
        assert_eq!(props.blend, Blend::Screen);
        assert!(!props.rotate);
        assert_eq!(props.speed, 2.5);
        assert_eq!(props.axis, [0.0, 1.0, 0.0]);
        assert_eq!(props.transition, 3.0);
        assert!(props.fade.is_some());
    }

    #[test]
    fn colons_spaces_and_unknown_keys_are_accepted() {
        let props = parse(
            "  blend : multiply \r\nbiomes=plains desert\nweather=rain\ndays=0 2-4\nheights=(-3)-64\n",
        );
        assert_eq!(props.blend, Blend::Multiply);
        assert_eq!(props.fade, None);
    }

    #[test]
    fn bad_values_fall_back_to_defaults() {
        let props =
            parse("blend=sparkle\nrotate=maybe\nspeed=-3\naxis=0 0 0\ntransition=NaN\nspeed=inf\n");
        assert_eq!(props.blend, Blend::Add);
        assert!(props.rotate);
        assert_eq!(props.speed, 1.0);
        assert_eq!(props.axis, [0.0, 0.0, 1.0]);
        assert_eq!(props.transition, 1.0);
        assert_eq!(parse("speed=1e30").speed, 1.0);
        assert_eq!(parse("axis=1 2").axis, [0.0, 0.0, 1.0]);
        assert_eq!(parse("axis=1 0 0 4").axis, [0.0, 0.0, 1.0]);
        assert_eq!(parse("axis=0 0 -5").axis, [0.0, 0.0, -1.0]);
        assert_eq!(parse("transition=600").transition, 1.0);
    }

    #[test]
    fn broken_fades_reject_the_layer() {
        for text in [
            "startFadeIn=17:00",
            "startFadeIn=17:00\nendFadeIn=18:00",
            "startFadeIn=17:00\nendFadeIn=18:00\nendFadeOut=25:00",
            "startFadeIn=17:00\nendFadeIn=18:00\nendFadeOut=7:61",
            "startFadeIn=17:00\nendFadeIn=18:00\nendFadeOut=noon",
            "startFadeIn=17:00\nendFadeIn=18:00\nstartFadeOut=x\nendFadeOut=6:00",
            "startFadeIn=17:00\nendFadeIn=18:00\nstartFadeOut=17:30\nendFadeOut=6:00",
            "startFadeIn=17:00\nendFadeIn=18:00\nendFadeOut=17:00",
            "endFadeOut=6:00",
        ] {
            assert_eq!(
                parse_properties(text.as_bytes()),
                Err(PropsError::BadFade),
                "{text}"
            );
        }
    }

    #[test]
    fn oversized_and_binary_files_are_handled() {
        let big = vec![b'#'; MAX_PROPERTIES_BYTES + 1];
        assert_eq!(
            parse_properties(&big),
            Err(PropsError::TooLarge(MAX_PROPERTIES_BYTES + 1))
        );
        let junk: Vec<u8> = (0..4096u32).map(|i| (i * 7919 % 256) as u8).collect();
        assert!(parse_properties(&junk).is_ok());
        assert!(parse_properties(&[0xFF, 0xFE, b'=', 0x00, b'\n', b':']).is_ok());
        let long = format!("source={}\n", "a".repeat(MAX_PROPERTIES_BYTES - 8));
        assert!(parse_properties(long.as_bytes()).is_ok());
    }

    #[test]
    fn clock_times_map_to_game_ticks() {
        assert_eq!(clock("6:00"), Some(0.0));
        assert_eq!(clock("12:00"), Some(6000.0));
        assert_eq!(clock("18:00"), Some(12_000.0));
        assert_eq!(clock("0:00"), Some(18_000.0));
        assert_eq!(clock("24:00"), Some(18_000.0));
        assert_eq!(clock("6:30"), Some(500.0));
        assert_eq!(clock("25:00"), None);
        assert_eq!(clock("6:60"), None);
        assert_eq!(clock("-1:00"), None);
        assert_eq!(clock("600"), None);
    }

    #[test]
    fn a_night_layer_fades_in_and_out_around_midnight() {
        let props = parse("startFadeIn=18:00\nendFadeIn=20:00\nendFadeOut=7:00");
        let fade = props.fade.unwrap();
        assert_eq!(fade.at(12_000.0), 0.0);
        assert!((fade.at(13_000.0) - 0.5).abs() < 1e-4);
        assert_eq!(fade.at(18_000.0), 1.0);
        assert_eq!(fade.at(18_000.0 + 24_000.0 * 3.0), 1.0);
        assert_eq!(fade.at(23_000.0), 1.0);
        assert!((fade.at(24_000.0) - 0.5).abs() < 1e-4);
        assert_eq!(fade.at(1000.0), 0.0);
        assert_eq!(fade.at(6000.0), 0.0);
        assert_eq!(fade.at(-12_000.0), fade.at(12_000.0));
    }

    #[test]
    fn a_given_fade_out_start_is_used() {
        let props = parse("startFadeIn=18:00\nendFadeIn=19:00\nstartFadeOut=4:00\nendFadeOut=6:00");
        let fade = props.fade.unwrap();
        assert_eq!(fade.at(21_000.0), 1.0);
        assert!((fade.at(23_000.0) - 0.5).abs() < 1e-4);
        assert_eq!(fade.at(0.0), 0.0);
    }

    #[test]
    fn sources_resolve_like_the_documented_paths() {
        let root = ROOTS[0];
        let folder = format!("{root}/sky/world0");
        let resolve = |s: Option<&str>| resolve_source(root, &folder, 3, s);
        assert_eq!(resolve(None).unwrap(), format!("{folder}/sky3.png"));
        assert_eq!(resolve(Some("./a.png")).unwrap(), format!("{folder}/a.png"));
        assert_eq!(resolve(Some("a")).unwrap(), format!("{folder}/a.png"));
        assert_eq!(
            resolve(Some("~/sky/b.png")).unwrap(),
            format!("{root}/sky/b.png")
        );
        assert_eq!(
            resolve(Some("textures/environment/x.png")).unwrap(),
            "assets/minecraft/textures/environment/x.png"
        );
        assert_eq!(
            resolve(Some("/mcpatcher/sky/world0/c.png")).unwrap(),
            "assets/minecraft/mcpatcher/sky/world0/c.png"
        );
        assert_eq!(
            resolve(Some("mypack:sky/d.png")).unwrap(),
            "assets/mypack/sky/d.png"
        );
        for bad in [
            "../../../secret.png",
            "./../x.png",
            "a//b.png",
            "C:\\x.png",
            "Bad Space:x.png",
            "",
            "with\0nul",
        ] {
            assert_eq!(resolve(Some(bad)), None, "{bad}");
        }
        assert_eq!(resolve(Some(&"a".repeat(MAX_SOURCE_LEN + 1))), None);
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        mako_assets::encode_png(&Image {
            width,
            height,
            rgba: vec![255; (width * height * 4) as usize],
        })
        .unwrap()
    }

    #[test]
    fn pack_layers_load_in_order_and_skip_broken_ones() {
        let folder = "assets/minecraft/mcpatcher/sky/world0";
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        let mut put = |path: String, bytes: Vec<u8>| files.insert(path, bytes);
        put(format!("{folder}/sky1.properties"), b"blend=add".to_vec());
        put(format!("{folder}/sky1.png"), png(6, 4));
        put(
            format!("{folder}/sky2.properties"),
            b"source=./sky1.png\nblend=alpha".to_vec(),
        );
        put(
            format!("{folder}/sky3.properties"),
            b"source=./wide.png".to_vec(),
        );
        put(format!("{folder}/wide.png"), png(8, 4));
        put(
            format!("{folder}/sky4.properties"),
            b"source=./junk.png".to_vec(),
        );
        put(format!("{folder}/junk.png"), b"not a png".to_vec());
        put(
            format!("{folder}/sky5.properties"),
            b"startFadeIn=1:00".to_vec(),
        );
        put(
            format!("{folder}/sky6.properties"),
            b"source=./none.png".to_vec(),
        );
        put(
            format!("{folder}/sky7.properties"),
            vec![b'#'; MAX_PROPERTIES_BYTES + 1],
        );
        put(format!("{folder}/sky9.properties"), b"blend=burn".to_vec());
        put(format!("{folder}/sky9.png"), png(3, 2));
        let mut reads = 0;
        let layers = load_pack_layers(|path| {
            reads += 1;
            files.get(path).cloned()
        });
        let blends: Vec<Blend> = layers.iter().map(|l| l.props.blend).collect();
        assert_eq!(blends, [Blend::Add, Blend::Alpha, Blend::Burn]);
        assert!(Arc::ptr_eq(&layers[0].image, &layers[1].image));
        assert!(reads < 200);
    }

    #[test]
    fn the_optifine_folder_wins_over_mcpatcher() {
        let layers = load_pack_layers(|path| match path {
            "assets/minecraft/optifine/sky/world0/sky0.properties" => Some(b"blend=dodge".to_vec()),
            "assets/minecraft/optifine/sky/world0/sky0.png" => Some(png(3, 2)),
            "assets/minecraft/mcpatcher/sky/world0/sky1.properties" => Some(b"blend=burn".to_vec()),
            "assets/minecraft/mcpatcher/sky/world0/sky1.png" => Some(png(3, 2)),
            _ => None,
        });
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].props.blend, Blend::Dodge);
        assert!(load_pack_layers(|_| None).is_empty());
    }

    #[test]
    fn layer_count_and_texture_size_are_capped() {
        let layers = load_pack_layers(|path| {
            if path.ends_with(".properties") {
                Some(Vec::new())
            } else {
                Some(png(3, 2))
            }
        });
        assert_eq!(layers.len(), MAX_LAYERS);
        let mut read = |path: &str| {
            if path.ends_with(".properties") {
                Some(Vec::new())
            } else {
                Some(png(6, 4))
            }
        };
        assert_eq!(load_with_budget(&mut read, 50).len(), 2);
        assert_eq!(load_with_budget(&mut read, 23).len(), 0);
    }

    #[test]
    fn oversized_textures_are_refused_by_the_decoder() {
        let huge = png(mako_assets::MAX_IMAGE_SIZE + 3, 2);
        let layers = load_pack_layers(|path| {
            if path.ends_with(".properties") {
                Some(Vec::new())
            } else {
                Some(huge.clone())
            }
        });
        assert!(layers.is_empty());
    }

    #[test]
    fn cube_images_must_be_three_by_two_squares() {
        let image = |w: u32, h: u32, len: usize| Image {
            width: w,
            height: h,
            rgba: vec![0; len],
        };
        assert!(valid_cube(&image(3, 2, 24)));
        assert!(valid_cube(&image(768, 512, 768 * 512 * 4)));
        assert!(!valid_cube(&image(768, 768, 768 * 768 * 4)));
        assert!(!valid_cube(&image(4, 2, 32)));
        assert!(!valid_cube(&image(3, 2, 23)));
        assert!(!valid_cube(&image(0, 0, 0)));
    }

    #[test]
    fn cube_faces_follow_the_template() {
        let center = |face| face_dir(face, 0.5, 0.5).normalize();
        assert_eq!(center(0), Vec3::NEG_Y);
        assert_eq!(center(1), Vec3::Y);
        assert_eq!(center(2), Vec3::Z);
        assert_eq!(center(3), Vec3::NEG_X);
        assert_eq!(center(4), Vec3::NEG_Z);
        assert_eq!(center(5), Vec3::X);
        assert!(face_dir(1, 0.5, 1.0).z < 0.0);
        assert!(face_dir(0, 0.5, 0.0).z < 0.0);
        assert!(face_dir(4, 1.0, 0.5).x > 0.0);
        for face in 2..6 {
            assert!(face_dir(face, 0.5, 0.0).y > 0.0);
        }
    }

    #[test]
    fn cube_lookup_inverts_the_face_directions() {
        for face in 0..6 {
            for (u, v) in [(0.1, 0.2), (0.5, 0.5), (0.9, 0.3), (0.25, 0.8)] {
                let (back, bu, bv) = cube_uv(face_dir(face, u, v) * 3.0);
                assert_eq!(back, face);
                assert!((bu - u).abs() < 1e-5 && (bv - v).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn transitions_move_at_the_given_speed() {
        assert_eq!(approach(0.0, 1.0, 0.5, 1.0), 0.5);
        assert_eq!(approach(1.0, 0.0, 0.25, 0.5), 0.5);
        assert_eq!(approach(0.0, 1.0, 0.1, 0.0), 1.0);
        assert_eq!(approach(0.0, 0.7, f32::INFINITY, 1.0), 0.7);
        assert_eq!(approach(0.2, 0.3, 5.0, 1.0), 0.3);
    }

    #[test]
    fn built_in_skies_are_valid_cubes_and_open_at_the_bottom() {
        for sky in [BuiltinSky::Nebula, BuiltinSky::Sunset, BuiltinSky::Clean] {
            let image = builtin_image(sky, 8);
            assert!(valid_cube(&image));
            let alpha = |x: u32, y: u32| image.rgba[((y * image.width + x) * 4 + 3) as usize];
            assert_eq!(alpha(12, 4), 255);
            assert_eq!(alpha(4, 4), 0);
            assert_eq!(builtin_image(sky, 8).rgba, image.rgba);
        }
        assert_eq!(builtin_image(BuiltinSky::Clean, 0).width, 3);
    }

    fn solid(width: u32, height: u32, top: [u8; 4], bottom: [u8; 4]) -> Image {
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            let color = if y < height / 2 { top } else { bottom };
            for _ in 0..width {
                rgba.extend_from_slice(&color);
            }
        }
        Image {
            width,
            height,
            rgba,
        }
    }

    fn cube_texel(cube: &Image, dir: Vec3) -> [u8; 4] {
        let (edge, a) = (cube.width / 3, dir.abs());
        let (face, s, t) = if a.y >= a.x && a.y >= a.z {
            if dir.y < 0.0 {
                (0, dir.x / a.y, dir.z / a.y)
            } else {
                (1, dir.x / a.y, -dir.z / a.y)
            }
        } else if a.z >= a.x {
            if dir.z > 0.0 {
                (2, -dir.x / a.z, -dir.y / a.z)
            } else {
                (4, dir.x / a.z, -dir.y / a.z)
            }
        } else if dir.x < 0.0 {
            (3, -dir.z / a.x, -dir.y / a.x)
        } else {
            (5, dir.z / a.x, -dir.y / a.x)
        };
        let local = |c: f32| (((c * 0.5 + 0.5) * edge as f32) as u32).min(edge - 1);
        let x = (face % 3) * edge + local(s);
        let y = (face / 3) * edge + local(t);
        let i = (y as usize * cube.width as usize + x as usize) * 4;
        [
            cube.rgba[i],
            cube.rgba[i + 1],
            cube.rgba[i + 2],
            cube.rgba[i + 3],
        ]
    }

    #[test]
    fn panoramas_wrap_the_whole_sky() {
        let image = solid(512, 256, [10, 20, 200, 255], [30, 160, 40, 255]);
        let cube = picture_cube(&image).unwrap();
        assert!(custom_sky_cube_shape(&cube));
        assert_eq!(cube_texel(&cube, Vec3::Y), [10, 20, 200, 255]);
        assert_eq!(cube_texel(&cube, -Vec3::Y), [30, 160, 40, 255]);
        let high = Vec3::new(1.0, 0.6, 0.3);
        assert_eq!(cube_texel(&cube, high), [10, 20, 200, 255]);
    }

    #[test]
    fn photos_cover_the_dome_and_fade_below_the_horizon() {
        let image = solid(400, 300, [200, 100, 50, 255], [90, 90, 90, 255]);
        let cube = picture_cube(&image).unwrap();
        assert!(custom_sky_cube_shape(&cube));
        assert_eq!(cube_texel(&cube, Vec3::Y), [200, 100, 50, 255]);
        assert_eq!(cube_texel(&cube, -Vec3::Y)[3], 0);
        assert_eq!(cube_texel(&cube, Vec3::new(1.0, 0.02, 0.0))[3], 255);
    }

    fn custom_sky_cube_shape(cube: &Image) -> bool {
        valid_cube(cube) && cube.width == cube.height / 2 * 3
    }

    #[test]
    fn bad_or_huge_pictures_are_refused() {
        let empty = Image {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
        assert!(picture_cube(&empty).is_none());
        let short = Image {
            width: 4,
            height: 4,
            rgba: vec![0; 10],
        };
        assert!(picture_cube(&short).is_none());
        let wide = Image {
            width: MAX_PICTURE_EDGE + 1,
            height: 1,
            rgba: vec![0; (MAX_PICTURE_EDGE as usize + 1) * 4],
        };
        assert!(picture_cube(&wide).is_none());
        let tiny = solid(1, 1, [1, 2, 3, 255], [1, 2, 3, 255]);
        let cube = picture_cube(&tiny).unwrap();
        assert_eq!(cube.width, MIN_PICTURE_CUBE_EDGE * 3);
    }
}
