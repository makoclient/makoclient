use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::clouds::Hole;
use crate::custom_sky::{BuiltinSky, CustomSkyLook, SkySource};
use crate::daylight::{Dimension, Environment, brightness, horizon_glow};
use crate::deferred::Deferred;
use crate::queue_gate::GatedQueue;

mod picture;

use picture::{HEIGHT, MARGIN, WIDTH};
pub use picture::{SmoothFont, WordsPicture};

const EM_ON_PLANE: f32 = 0.105;
const WIDEST_ON_PLANE: f32 = 1.8;
const LEVEL_DEGREES: f32 = 20.0;
const LOWEST_DEGREES: f32 = 12.0;
const ABOVE_LOOK_DEGREES: f32 = 4.0;
const HIGHEST_DEGREES: f32 = 62.0;
const UPRIGHT_DEGREES: f32 = 24.0;
const NEAR_DEGREES: [f32; 2] = [18.0, 11.0];
const COMING_SECONDS: [f32; 2] = [0.45, 0.85];
const LONG_EM: f32 = 16.0;
const GOING_SECONDS: f32 = 0.38;
const DRIFT_EM: f32 = 0.5;
const LOST_SECONDS: f32 = 1.0;
const LEFT_IN_RAIN: f32 = 0.6;
const ROOM_WAITS_SECONDS: f32 = 1.5;
const ROOM_CLOSES_SECONDS: f32 = 2.5;
const ROOM_GROWS_PER_SECOND: f32 = 7.0;
const ROOM_SHRINKS_PER_SECOND: f32 = 0.5;

pub struct SkyWords {
    pub line: Option<Arc<WordsPicture>>,
    pub size: f32,
    pub color: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    yaw: f32,
    up: f32,
}

impl Place {
    fn ahead(yaw: f32, pitch: f32) -> Self {
        let pitch = pitch.to_degrees();
        let level = (pitch + LEVEL_DEGREES).clamp(LOWEST_DEGREES, LEVEL_DEGREES);
        let up = level
            .max(pitch + ABOVE_LOOK_DEGREES)
            .min(HIGHEST_DEGREES)
            .to_radians();
        Self { yaw, up }
    }

    fn near(self, other: Self) -> bool {
        let around = (self.yaw - other.yaw + PI).rem_euclid(TAU) - PI;
        let [aside, above] = NEAR_DEGREES.map(f32::to_radians);
        around.abs() < aside && (self.up - other.up).abs() < above
    }

    fn plane(self) -> Plane {
        let lean = ((self.up - UPRIGHT_DEGREES.to_radians()) * 1.6).clamp(0.0, self.up);
        let (sin, cos) = self.yaw.sin_cos();
        let ahead = Vec3::new(-sin * lean.cos(), lean.sin(), -cos * lean.cos());
        let right = Vec3::new(cos, 0.0, -sin);
        let up = right.cross(ahead);
        Plane {
            middle: ahead + up * (self.up - lean).tan(),
            right,
            up,
        }
    }
}

struct Plane {
    middle: Vec3,
    right: Vec3,
    up: Vec3,
}

impl Plane {
    fn corners(&self, view_proj: &Mat4, [left, below, right, above]: [f32; 4]) -> [[f32; 4]; 4] {
        [(left, below), (right, below), (left, above), (right, above)].map(|(x, y)| {
            let corner = self.middle + self.right * x + self.up * y;
            (*view_proj * corner.extend(0.0)).to_array()
        })
    }
}

fn out_of_sight(corners: &[[f32; 4]; 4]) -> bool {
    let beyond = |side: fn(&[f32; 4]) -> bool| corners.iter().all(side);
    beyond(|[x, _, _, w]| *x > *w)
        || beyond(|[x, _, _, w]| *x < -*w)
        || beyond(|[_, y, _, w]| *y > *w)
        || beyond(|[_, y, _, w]| *y < -*w)
}

struct Shown {
    picture: Arc<WordsPicture>,
    place: Place,
    age: f32,
    gone: Option<f32>,
    unseen: f32,
}

impl Shown {
    fn em(&self, size: f32) -> f32 {
        (EM_ON_PLANE * size).min(WIDEST_ON_PLANE / self.picture.wide.max(1.0))
    }

    fn corners(&self, view: &View, [x, below, above]: [f32; 3]) -> [[f32; 4]; 4] {
        let em = self.em(view.size);
        let edges = [-x, below, x, above].map(|edge| edge * em);
        self.place.plane().corners(&view.proj, edges)
    }

    fn going(&self) -> f32 {
        smooth(self.gone.unwrap_or(0.0) / GOING_SECONDS)
    }

    fn front(&self) -> f32 {
        let length = (self.picture.wide * self.picture.rows as f32 / LONG_EM).min(1.0);
        let coming = COMING_SECONDS[0] + (COMING_SECONDS[1] - COMING_SECONDS[0]) * length;
        self.age / coming * 1.5 - 0.1
    }

    fn half(&self, size: f32) -> [f32; 2] {
        let seen = self.em(size) / self.place.plane().middle.length();
        [self.picture.wide / 2.0, self.picture.half_height()].map(|half| half * seen)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Room {
    place: Place,
    half: [f32; 2],
    open: f32,
    empty: f32,
}

impl Room {
    fn step(&mut self, words: Option<[f32; 2]>, passed: f32) {
        let Some(words) = words else {
            self.empty += passed;
            if self.empty > ROOM_WAITS_SECONDS {
                self.open -= passed / ROOM_CLOSES_SECONDS;
            }
            return;
        };
        self.empty = 0.0;
        self.open = (self.open + passed / COMING_SECONDS[1]).min(1.0);
        for (half, wanted) in self.half.iter_mut().zip(words) {
            let rate = if wanted > *half {
                ROOM_GROWS_PER_SECOND
            } else {
                ROOM_SHRINKS_PER_SECOND
            };
            *half += (wanted - *half) * (1.0 - (-rate * passed).exp());
        }
    }

    fn hole(self) -> Hole {
        let Plane { middle, right, .. } = self.place.plane();
        Hole {
            ahead: middle.normalize().extend(self.half[0]).to_array(),
            right: right.extend(self.half[1]).to_array(),
            open: smooth(self.open),
        }
    }
}

struct View {
    proj: Mat4,
    ahead: Place,
    size: f32,
}

#[derive(Default)]
struct Stage {
    shown: [Option<Shown>; 2],
    current: usize,
    place: Option<Place>,
    rooms: [Option<Room>; 2],
}

impl Stage {
    fn step(
        &mut self,
        line: Option<&Arc<WordsPicture>>,
        view: &View,
        passed: f32,
    ) -> Option<usize> {
        for slot in &mut self.shown {
            if let Some(shown) = slot {
                shown.age += passed;
                shown.gone = shown.gone.map(|gone| gone + passed);
            }
            slot.take_if(|shown| shown.gone.is_some_and(|gone| gone >= GOING_SECONDS));
        }
        let current = self.shown[self.current]
            .as_mut()
            .filter(|shown| shown.gone.is_none());
        if let Some(shown) = current {
            if line.is_some_and(|line| Arc::ptr_eq(line, &shown.picture)) {
                let middle = shown.corners(view, [0.0; 3]);
                let lost = out_of_sight(&middle) && !shown.place.near(view.ahead);
                shown.unseen = if lost { shown.unseen + passed } else { 0.0 };
                if shown.unseen < LOST_SECONDS {
                    return None;
                }
            }
            shown.gone = Some(0.0);
        }
        let line = line?;
        let place = self.place.filter(|place| place.near(view.ahead));
        let place = *self.place.insert(place.unwrap_or(view.ahead));
        self.current = 1 - self.current;
        self.shown[self.current] = Some(Shown {
            picture: line.clone(),
            place,
            age: 0.0,
            gone: None,
            unseen: 0.0,
        });
        Some(self.current)
    }

    fn make_room(&mut self, size: f32, passed: f32) {
        let words = self.shown[self.current]
            .as_ref()
            .filter(|shown| shown.gone.is_none())
            .map(|shown| (shown.place, shown.half(size)));
        for slot in &mut self.rooms {
            if let Some(room) = slot {
                let here = words.filter(|(place, _)| *place == room.place);
                room.step(here.map(|(_, half)| half), passed);
            }
            slot.take_if(|room| room.empty > 0.0 && room.open <= 0.0);
        }
        let Some((place, half)) = words else {
            return;
        };
        if self.rooms.iter().flatten().any(|room| room.place == place) {
            return;
        }
        let open = |slot: &Option<Room>| slot.map_or(-1.0, |room| room.open);
        let second = open(&self.rooms[1]) < open(&self.rooms[0]);
        self.rooms[usize::from(second)] = Some(Room {
            place,
            half,
            open: 0.0,
            empty: 0.0,
        });
    }
}

fn smooth(part: f32) -> f32 {
    let part = part.clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Palette {
    top: [f32; 3],
    low: [f32; 3],
    near: [f32; 3],
    far: [f32; 3],
    deep: [f32; 3],
    shade: f32,
    glow: f32,
}

const NEBULA: Palette = Palette {
    top: [1.0, 0.985, 1.0],
    low: [0.77, 0.69, 1.0],
    near: [0.62, 0.30, 1.0],
    far: [0.20, 0.45, 1.0],
    deep: [0.03, 0.01, 0.10],
    shade: 0.55,
    glow: 1.5,
};
const SUNSET: Palette = Palette {
    top: [1.0, 0.99, 0.94],
    low: [1.0, 0.80, 0.60],
    near: [1.0, 0.46, 0.24],
    far: [1.0, 0.25, 0.35],
    deep: [0.22, 0.03, 0.14],
    shade: 0.55,
    glow: 1.1,
};
const DAY: Palette = Palette {
    top: [1.0, 1.0, 1.0],
    low: [0.91, 0.96, 1.0],
    near: [0.80, 0.92, 1.0],
    far: [0.60, 0.80, 1.0],
    deep: [0.03, 0.16, 0.46],
    shade: 0.75,
    glow: 0.25,
};
const NIGHT: Palette = Palette {
    top: [0.98, 0.99, 1.0],
    low: [0.68, 0.78, 1.0],
    near: [0.30, 0.46, 1.0],
    far: [0.20, 0.30, 1.0],
    deep: [0.0, 0.01, 0.06],
    shade: 0.4,
    glow: 1.4,
};

impl Palette {
    fn mix(self, other: Self, part: f32) -> Self {
        let one = |a: f32, b: f32| a + (b - a) * part;
        let all = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| one(a[i], b[i]));
        Self {
            top: all(self.top, other.top),
            low: all(self.low, other.low),
            near: all(self.near, other.near),
            far: all(self.far, other.far),
            deep: all(self.deep, other.deep),
            shade: one(self.shade, other.shade),
            glow: one(self.glow, other.glow),
        }
    }

    fn of(env: &Environment, look: Option<CustomSkyLook>) -> Self {
        match env.dimension {
            Dimension::Overworld => {}
            Dimension::Nether => return SUNSET,
            Dimension::End => return NEBULA,
        }
        let dusk = horizon_glow(env.angle).map_or(0.0, |glow| glow.alpha);
        let plain = NIGHT
            .mix(DAY, brightness(env.angle))
            .mix(SUNSET, dusk * 0.8);
        let custom = match look.map(|look| look.source) {
            Some(SkySource::Builtin(BuiltinSky::Nebula)) => NEBULA,
            Some(SkySource::Builtin(BuiltinSky::Sunset)) => SUNSET,
            Some(SkySource::Builtin(BuiltinSky::Clean)) => DAY,
            Some(SkySource::Pack) | None => return plain,
        };
        custom.mix(plain, env.weather.rain.clamp(0.0, 1.0))
    }

    fn colored(self, color: [f32; 3]) -> Self {
        let toward = |to: f32, part: f32| color.map(|c| c + (to - c) * part);
        Self {
            top: toward(1.0, 0.85),
            low: toward(1.0, 0.35),
            near: color,
            far: toward(0.0, 0.3),
            deep: toward(0.0, 0.9),
            shade: self.shade,
            glow: self.glow.max(0.6),
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Uniform {
    corners: [[f32; 4]; 4],
    edges: [f32; 4],
    words: [f32; 4],
    time: [f32; 4],
    top: [f32; 4],
    low: [f32; 4],
    near: [f32; 4],
    far: [f32; 4],
    deep: [f32; 4],
}

fn uniform(shown: &Shown, view: &View, palette: &Palette, strength: f32, seconds: f32) -> Uniform {
    let picture = &shown.picture;
    let going = shown.going();
    let side = picture.wide / 2.0 + MARGIN;
    let height = picture.half_height() + MARGIN;
    let rise = DRIFT_EM * going;
    let with = |[r, g, b]: [f32; 3], last: f32| [r, g, b, last];
    Uniform {
        corners: shown.corners(view, [side, rise - height, rise + height]),
        edges: [-side, -height, side, height],
        words: [picture.rows as f32, picture.wide, picture.em, strength],
        time: [shown.front(), going, (seconds * 1.1).rem_euclid(TAU), 0.0],
        top: with(palette.top, 0.0),
        low: with(palette.low, 0.0),
        near: with(palette.near, palette.glow),
        far: with(palette.far, 0.0),
        deep: with(palette.deep, palette.shade),
    }
}

struct Slot {
    uniform: wgpu::Buffer,
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
}

struct Pipelines {
    always: wgpu::RenderPipeline,
    behind: wgpu::RenderPipeline,
}

pub(crate) struct SkyWordsRenderer {
    queue: GatedQueue,
    slots: [Slot; 2],
    pipelines: Deferred<Pipelines>,
    words: SkyWords,
    stage: Stage,
    last_seconds: Option<f32>,
    drawn: [bool; 2],
    holes: [Hole; 2],
}

impl SkyWordsRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky words"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sky words"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let slots = std::array::from_fn(|_| Slot::new(device, &layout, &sampler));
        let pipelines = {
            let device = device.clone();
            Deferred::now(move || Pipelines::new(&device, &layout, format, depth_format))
        };
        Self {
            queue: queue.clone(),
            slots,
            pipelines,
            words: SkyWords {
                line: None,
                size: 1.0,
                color: None,
            },
            stage: Stage::default(),
            last_seconds: None,
            drawn: [false; 2],
            holes: [Hole::NONE; 2],
        }
    }

    pub fn set(&mut self, words: SkyWords) {
        self.words = words;
    }

    pub fn prepare(
        &mut self,
        sky_view_proj: &Mat4,
        look: [f32; 2],
        env: &Environment,
        custom: Option<CustomSkyLook>,
        seconds: f32,
    ) {
        let passed = self
            .last_seconds
            .map_or(0.0, |last| (seconds - last).max(0.0));
        self.last_seconds = Some(seconds);
        let view = View {
            proj: *sky_view_proj,
            ahead: Place::ahead(look[0], look[1]),
            size: self.words.size,
        };
        let new = self.stage.step(self.words.line.as_ref(), &view, passed);
        if let Some(index) = new
            && let Some(shown) = &self.stage.shown[index]
        {
            self.slots[index].write(&self.queue, &shown.picture);
        }
        self.stage.make_room(view.size, passed);
        let plain = Palette::of(env, custom);
        let palette = self.words.color.map_or(plain, |color| plain.colored(color));
        let hidden = env.bodies_hidden || !env.clouds;
        self.holes = self.stage.rooms.map(|room| {
            let room = room.filter(|_| !hidden);
            room.map_or(Hole::NONE, Room::hole)
        });
        let strength = 1.0 - (1.0 - LEFT_IN_RAIN) * env.weather.rain.clamp(0.0, 1.0);
        for (index, slot) in self.slots.iter().enumerate() {
            let shown = self.stage.shown[index].as_ref().filter(|_| !hidden);
            self.drawn[index] = shown.is_some();
            if let Some(shown) = shown {
                let uniform = uniform(shown, &view, &palette, strength, seconds);
                self.queue
                    .write_buffer(&slot.uniform, 0, bytemuck::bytes_of(&uniform));
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.drawn.contains(&true)
    }

    pub fn holes(&self) -> [Hole; 2] {
        self.holes
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(|pipelines| &pipelines.always, pass);
    }

    pub fn draw_behind(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(|pipelines| &pipelines.behind, pass);
    }

    fn draw_with(
        &self,
        pick: fn(&Pipelines) -> &wgpu::RenderPipeline,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        if !self.is_active() {
            return;
        }
        pass.set_pipeline(pick(&self.pipelines));
        let current = self.stage.current;
        for index in [1 - current, current] {
            if self.drawn[index] {
                pass.set_bind_group(0, &self.slots[index].group, &[]);
                pass.draw(0..4, 0..1);
            }
        }
    }
}

impl Slot {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky words"),
            size: std::mem::size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sky words"),
            size: PICTURE,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky words"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Self {
            uniform,
            texture,
            group,
        }
    }

    fn write(&self, queue: &GatedQueue, picture: &WordsPicture) {
        queue.write_texture(
            self.texture.as_image_copy(),
            bytemuck::cast_slice(&picture.texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(PICTURE.width * 2),
                rows_per_image: Some(PICTURE.height),
            },
            PICTURE,
        );
    }
}

const PICTURE: wgpu::Extent3d = wgpu::Extent3d {
    width: WIDTH as u32,
    height: HEIGHT as u32,
    depth_or_array_layers: 1,
};

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky words"),
            bind_group_layouts: &[Some(layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("sky_words.wgsl"));
        let make = |compare| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sky words"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            always: make(wgpu::CompareFunction::Always),
            behind: make(wgpu::CompareFunction::LessEqual),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::daylight::{SkyState, WeatherView};

    fn words(rows: usize, wide: f32) -> Arc<WordsPicture> {
        Arc::new(WordsPicture {
            texels: vec![[255, 128]; WIDTH * HEIGHT],
            rows,
            wide,
            em: 64.0,
        })
    }

    fn view(yaw: f32, pitch: f32) -> View {
        let (yaw, pitch) = (yaw.to_radians(), pitch.to_radians());
        let camera = Camera::new(Vec3::ZERO, yaw, pitch);
        View {
            proj: camera.sky_view_proj_with(16.0 / 9.0, 0.1, 100.0, Mat4::IDENTITY),
            ahead: Place::ahead(yaw, pitch),
            size: 1.0,
        }
    }

    fn middle(place: Place, view: &View) -> [f32; 2] {
        let [x, y, _, w] = place.plane().corners(&view.proj, [0.0; 4])[0];
        [x / w, y / w]
    }

    #[test]
    fn words_come_up_above_the_middle_of_the_view() {
        for (pitch, up) in [
            (0.0, 20.0),
            (-4.0, 16.0),
            (-40.0, 12.0),
            (10.0, 20.0),
            (30.0, 34.0),
            (80.0, 62.0),
        ] {
            let place = Place::ahead(1.0, f32::to_radians(pitch));
            assert!((place.up.to_degrees() - up).abs() < 1e-3, "{pitch}");
        }
        for yaw in [0.0, 130.0, -77.0] {
            for pitch in [-8.0, 0.0, 15.0, 35.0, 55.0] {
                let view = view(yaw, pitch);
                let [x, y] = middle(view.ahead, &view);
                assert!(x.abs() < 1e-3, "{yaw} {pitch}: {x}");
                assert!((0.05..0.62).contains(&y), "{yaw} {pitch}: {y}");
            }
        }
    }

    #[test]
    fn words_are_upright_and_read_from_left_to_right() {
        for pitch in [0.0, 50.0] {
            let view = view(40.0, pitch);
            let corners = view
                .ahead
                .plane()
                .corners(&view.proj, [-0.5, -0.1, 0.5, 0.1]);
            let at = corners.map(|[x, y, _, w]| [x / w, y / w]);
            assert!(at[0][0] < -0.2 && at[1][0] > 0.2, "{at:?}");
            assert!(at[2][1] > at[0][1] && at[3][1] > at[1][1], "{at:?}");
            assert!((at[0][1] - at[1][1]).abs() < 1e-3, "{at:?}");
            assert!(!out_of_sight(&corners));
        }
        let corners = view(40.0, 0.0).ahead.plane();
        for yaw in [130.0, 220.0, 310.0] {
            let corners = corners.corners(&view(yaw, 0.0).proj, [-0.5, -0.1, 0.5, 0.1]);
            assert!(out_of_sight(&corners), "{yaw}");
        }
    }

    #[test]
    fn new_words_take_over_from_the_last_ones() {
        let mut stage = Stage::default();
        let (first, second) = (words(1, 5.0), words(2, 9.0));
        let ahead = view(0.0, 0.0);
        assert_eq!(stage.step(None, &ahead, 0.1), None);
        assert_eq!(stage.step(Some(&first), &ahead, 0.1), Some(1));
        for _ in 0..20 {
            assert_eq!(stage.step(Some(&first), &ahead, 0.1), None);
        }
        let shown = stage.shown[1].as_ref().unwrap();
        assert!((shown.age - 2.0).abs() < 1e-3 && shown.front() > 1.45);
        assert_eq!(stage.step(Some(&second), &ahead, 0.1), Some(0));
        assert_eq!(stage.shown[1].as_ref().unwrap().going(), 0.0);
        assert_eq!(stage.step(Some(&second), &ahead, GOING_SECONDS / 2.0), None);
        let going = stage.shown[1].as_ref().unwrap().going();
        assert!((going - 0.5).abs() < 1e-3, "{going}");
        assert_eq!(stage.step(Some(&second), &ahead, GOING_SECONDS), None);
        assert!(stage.shown[1].is_none());
        assert_eq!(stage.step(None, &ahead, 0.1), None);
        assert_eq!(stage.step(None, &ahead, GOING_SECONDS), None);
        assert!(stage.shown.iter().all(Option::is_none));
        assert_eq!(stage.step(Some(&second), &ahead, 0.1), Some(1));
    }

    #[test]
    fn words_keep_their_place_until_the_player_looks_elsewhere() {
        let mut stage = Stage::default();
        let lines = [words(1, 5.0), words(1, 6.0), words(1, 7.0)];
        let place = |stage: &Stage| stage.shown[stage.current].as_ref().unwrap().place;
        stage.step(Some(&lines[0]), &view(170.0, 0.0), 0.1);
        let first = place(&stage);
        stage.step(Some(&lines[1]), &view(-175.0, 5.0), 0.1);
        assert_eq!(place(&stage), first);
        let aside = view(-140.0, 0.0);
        stage.step(Some(&lines[2]), &aside, 0.1);
        assert_eq!(place(&stage), aside.ahead);
    }

    #[test]
    fn words_that_cannot_be_read_come_up_again_where_the_player_looks() {
        let line = words(1, 5.0);
        let ahead = view(0.0, 0.0);
        for yaw in [60.0, 180.0] {
            let mut stage = Stage::default();
            let aside = view(yaw, 0.0);
            stage.step(Some(&line), &ahead, 0.1);
            stage.step(Some(&line), &ahead, 2.0);
            let first = stage.shown[1].as_ref().unwrap();
            let gone = out_of_sight(&first.corners(&aside, [2.5, -0.5, 0.5]));
            assert_eq!(gone, yaw == 180.0);
            let half = LOST_SECONDS / 2.0;
            assert_eq!(stage.step(Some(&line), &aside, half), None);
            assert_eq!(stage.step(Some(&line), &aside, half), Some(0));
            let places = stage.shown.each_ref().map(|shown| {
                let shown = shown.as_ref().unwrap();
                (shown.place, shown.gone)
            });
            assert_eq!(places, [(aside.ahead, None), (ahead.ahead, Some(0.0))]);
            assert_eq!(stage.step(Some(&line), &aside, 2.0), None);
            assert!(stage.shown[0].is_some() && stage.shown[1].is_none());
        }
    }

    #[test]
    fn words_wait_above_a_player_who_looks_down() {
        let mut stage = Stage::default();
        let (line, down) = (words(1, 5.0), view(0.0, -50.0));
        assert_eq!(stage.step(Some(&line), &down, 0.1), Some(1));
        let shown = stage.shown[1].as_ref().unwrap();
        assert!(out_of_sight(&shown.corners(&down, [0.0; 3])));
        for _ in 0..30 {
            assert_eq!(stage.step(Some(&line), &down, 0.1), None);
        }
    }

    fn play(stage: &mut Stage, line: Option<&Arc<WordsPicture>>, view: &View, seconds: f32) {
        for _ in 0..(seconds * 100.0).round() as u32 {
            stage.step(line, view, 0.01);
            stage.make_room(view.size, 0.01);
        }
    }

    #[test]
    fn clouds_make_room_for_the_words_and_close_a_while_after_them() {
        let mut stage = Stage::default();
        let (line, ahead) = (words(1, 10.0), view(0.0, 0.0));
        play(&mut stage, Some(&line), &ahead, 0.01);
        assert_eq!(stage.rooms[0].unwrap().hole().open, 0.0);
        assert_eq!(stage.rooms[1], None);
        play(&mut stage, Some(&line), &ahead, 1.0);
        let hole = stage.rooms[0].unwrap().hole();
        let [x, y, z, half] = hole.ahead;
        assert!(x.abs() < 1e-6 && z < 0.0);
        assert!((y - f32::to_radians(20.0).sin()).abs() < 1e-5, "{y}");
        let far = 1.0 / f32::to_radians(20.0).cos();
        assert!((half - 5.0 * EM_ON_PLANE / far).abs() < 1e-5, "{half}");
        assert_eq!((hole.open, hole.right[0]), (1.0, 1.0));
        play(&mut stage, None, &ahead, ROOM_WAITS_SECONDS - 0.1);
        assert_eq!(stage.rooms[0].unwrap().hole(), hole);
        play(&mut stage, None, &ahead, ROOM_CLOSES_SECONDS / 2.0 + 0.1);
        let open = stage.rooms[0].unwrap().hole().open;
        assert!((open - 0.5).abs() < 0.05, "{open}");
        play(&mut stage, None, &ahead, ROOM_CLOSES_SECONDS / 2.0 + 0.1);
        assert!(stage.rooms.iter().all(Option::is_none));
    }

    #[test]
    fn clouds_stay_away_from_one_line_to_the_next() {
        let mut stage = Stage::default();
        let lines = [words(1, 6.0), words(2, 11.0), words(1, 2.0)];
        let ahead = view(0.0, 0.0);
        let half = |stage: &Stage| stage.rooms[0].unwrap().half[0];
        play(&mut stage, Some(&lines[0]), &ahead, 1.5);
        let first = half(&stage);
        for line in [None, Some(&lines[1])] {
            for _ in 0..30 {
                play(&mut stage, line, &ahead, 0.01);
                assert_eq!(stage.rooms[0].unwrap().open, 1.0);
            }
        }
        let wide = half(&stage) / first;
        assert!((1.6..1.84).contains(&wide), "{wide}");
        play(&mut stage, Some(&lines[2]), &ahead, 0.5);
        let calm = half(&stage) / first;
        assert!((1.3..1.7).contains(&calm), "{calm}");
        assert_eq!(stage.rooms[1], None);
    }

    #[test]
    fn words_elsewhere_get_a_room_of_their_own() {
        let mut stage = Stage::default();
        let line = words(1, 6.0);
        let open = |stage: &Stage| stage.rooms.map(|room| room.map(|room| room.open));
        play(&mut stage, Some(&line), &view(0.0, 0.0), 2.0);
        play(&mut stage, None, &view(90.0, 0.0), 0.5);
        play(&mut stage, Some(&words(1, 5.0)), &view(90.0, 0.0), 0.01);
        assert_eq!(open(&stage), [Some(1.0), Some(0.0)]);
        play(&mut stage, Some(&line), &view(180.0, 0.0), 0.01);
        let places = stage.rooms.map(|room| room.unwrap().place.yaw.to_degrees());
        assert!((places[1] - 180.0).abs() < 1e-3, "{places:?}");
    }

    #[test]
    fn colours_suit_the_sky() {
        let env = |time, dimension, rain| {
            let state = SkyState {
                time,
                dimension,
                ..SkyState::default()
            };
            let weather = WeatherView {
                rain,
                ..WeatherView::default()
            };
            Environment::with_weather(state, Some(12), weather)
        };
        let builtin = |sky| {
            Some(CustomSkyLook {
                source: SkySource::Builtin(sky),
                brightness: 1.0,
                speed: 1.0,
                sun: true,
                moon: true,
                stars: true,
            })
        };
        let close = |a: Palette, b: Palette| {
            let parts = |p: Palette| {
                let strengths = [p.shade, p.glow, 0.0];
                [p.top, p.low, p.near, p.far, p.deep, strengths].concat()
            };
            let pairs = parts(a).into_iter().zip(parts(b));
            pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max) < 1e-5
        };
        let noon = env(6000.0, Dimension::Overworld, 0.0);
        let midnight = env(18000.0, Dimension::Overworld, 0.0);
        assert!(close(Palette::of(&noon, None), DAY));
        assert!(close(Palette::of(&midnight, None), NIGHT));
        let nebula = builtin(BuiltinSky::Nebula);
        assert_eq!(Palette::of(&noon, nebula), NEBULA);
        let rain = env(6000.0, Dimension::Overworld, 1.0);
        assert!(close(Palette::of(&rain, nebula), DAY));
        let end = env(6000.0, Dimension::End, 0.0);
        assert_eq!(Palette::of(&end, None), NEBULA);
        let red = NIGHT.colored([1.0, 0.0, 0.0]);
        assert_eq!((red.near, red.glow), ([1.0, 0.0, 0.0], NIGHT.glow));
        assert!(red.top[1] > 0.8 && red.low[1] < 0.4);
    }

    #[test]
    fn very_wide_words_are_drawn_smaller() {
        let shown = |wide| Shown {
            picture: words(2, wide),
            place: Place::ahead(0.0, 0.0),
            age: 9.0,
            gone: None,
            unseen: 0.0,
        };
        assert_eq!(shown(0.0).em(1.7), EM_ON_PLANE * 1.7);
        assert_eq!(shown(11.0).em(1.5), EM_ON_PLANE * 1.5);
        for size in [1.0, 1.7] {
            let wide = shown(30.0).em(size) * 30.0;
            assert!((wide - WIDEST_ON_PLANE).abs() < 1e-5, "{size}: {wide}");
        }
    }
}
