//! Words written across the sky, like the line of a song that is sung right now.
//!
//! They stand on an upright plane far away, so they look the same on every screen and stay where
//! they were written while the player looks around. Everything nearer hides them. Clouds make room.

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

/// An em on the plane, which is one away from the eye.
const SIZE: f32 = 0.105;
/// Words that would be wider on the plane are drawn smaller to stay on the screen.
const WIDEST: f32 = 1.8;
/// How high above the horizon the words stand, in degrees: this much for a player who looks straight
/// ahead, lower for one who looks down, and always a little above the middle of the screen.
const LEVEL: f32 = 20.0;
const LOWEST: f32 = 12.0;
const ABOVE: f32 = 4.0;
const HIGHEST: f32 = 62.0;
/// Up to this height the plane is upright, above it leans towards the eye.
const UPRIGHT: f32 = 24.0;
/// The next words stand where the last ones did unless the player looks this much elsewhere.
const NEAR: [f32; 2] = [18.0, 11.0];
/// How long the words take to come up, the shortest ones and those of `LONG` em or more.
const COMING: [f32; 2] = [0.45, 0.85];
const LONG: f32 = 16.0;
const GOING: f32 = 0.38;
/// How far they drift up while they go.
const DRIFT: f32 = 0.5;
/// After so long out of sight the words come up again where the player looks.
const LOST: f32 = 1.0;
/// How much of the words heavy rain leaves.
const IN_RAIN: f32 = 0.6;

/// What the sky shows from now on.
pub struct SkyWords {
    pub line: Option<Arc<WordsPicture>>,
    /// 1 is the normal size.
    pub size: f32,
    /// Without a colour the words take one that suits the sky.
    pub color: Option<[f32; 3]>,
}

/// Where words stand, in radians: around like the camera's yaw and above the horizon.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    yaw: f32,
    up: f32,
}

impl Place {
    /// For a player who looks there.
    fn ahead(yaw: f32, pitch: f32) -> Self {
        let pitch = pitch.to_degrees();
        let level = (pitch + LEVEL).clamp(LOWEST, LEVEL);
        let up = level.max(pitch + ABOVE).min(HIGHEST).to_radians();
        Self { yaw, up }
    }

    fn near(self, other: Self) -> bool {
        let around = (self.yaw - other.yaw + PI).rem_euclid(TAU) - PI;
        let [aside, above] = NEAR.map(f32::to_radians);
        around.abs() < aside && (self.up - other.up).abs() < above
    }

    fn plane(self) -> Plane {
        let lean = ((self.up - UPRIGHT.to_radians()) * 1.6).clamp(0.0, self.up);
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
    /// The corners of a rectangle around the middle in clip space: below, then above, left first.
    fn corners(&self, view_proj: &Mat4, [left, below, right, above]: [f32; 4]) -> [[f32; 4]; 4] {
        [(left, below), (right, below), (left, above), (right, above)].map(|(x, y)| {
            let corner = self.middle + self.right * x + self.up * y;
            (*view_proj * corner.extend(0.0)).to_array()
        })
    }
}

/// Whether nothing between the corners can be on the screen.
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
    /// Seconds since they began to come up, since they began to go, and out of sight.
    age: f32,
    gone: Option<f32>,
    unseen: f32,
}

impl Shown {
    fn em(&self, size: f32) -> f32 {
        (SIZE * size).min(WIDEST / self.picture.wide.max(1.0))
    }

    fn corners(&self, view: &View, [x, below, above]: [f32; 3]) -> [[f32; 4]; 4] {
        let em = self.em(view.size);
        let edges = [-x, below, x, above].map(|edge| edge * em);
        self.place.plane().corners(&view.proj, edges)
    }

    /// 0 to 1.
    fn going(&self) -> f32 {
        smooth(self.gone.unwrap_or(0.0) / GOING)
    }

    /// How far the edge of the light that writes the words has come, 1 is the end of the last row.
    fn front(&self) -> f32 {
        let length = (self.picture.wide * self.picture.rows as f32 / LONG).min(1.0);
        let coming = COMING[0] + (COMING[1] - COMING[0]) * length;
        self.age / coming * 1.5 - 0.1
    }

    /// Where the clouds make room.
    fn hole(&self, size: f32) -> Hole {
        let em = self.em(size);
        let Plane { middle, right, .. } = self.place.plane();
        let far = middle.length();
        let half =
            [self.picture.wide / 2.0, self.picture.half_height()].map(|half| half * em / far);
        Hole {
            ahead: (middle / far).extend(half[0]).to_array(),
            right: right.extend(half[1]).to_array(),
            open: smooth(self.age / COMING[1]) * (1.0 - self.going()),
        }
    }
}

struct View {
    proj: Mat4,
    ahead: Place,
    size: f32,
}

/// The words that are there and, for a moment, the ones before them.
#[derive(Default)]
struct Stage {
    shown: [Option<Shown>; 2],
    current: usize,
    place: Option<Place>,
}

impl Stage {
    /// Goes on by some seconds. Says which of the two has other words now.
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
            slot.take_if(|shown| shown.gone.is_some_and(|gone| gone >= GOING));
        }
        let current = self.shown[self.current]
            .as_mut()
            .filter(|shown| shown.gone.is_none());
        if let Some(shown) = current {
            if line.is_some_and(|line| Arc::ptr_eq(line, &shown.picture)) {
                let half = shown.picture.half_height();
                let corners = shown.corners(view, [shown.picture.wide / 2.0, -half, half]);
                shown.unseen = if out_of_sight(&corners) {
                    shown.unseen + passed
                } else {
                    0.0
                };
                if shown.unseen >= LOST {
                    shown.place = view.ahead;
                    shown.age = 0.0;
                    self.place = Some(view.ahead);
                }
                return None;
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
}

fn smooth(part: f32) -> f32 {
    let part = part.clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// The colours of the letters from top to bottom, of the glow near them and further away, and of the
/// shade behind them, with the strength of the shade and of the glow.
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

    /// What suits a sky.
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

    /// The same light in one colour.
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
    /// Left, below, right and above, in em from the middle of the words.
    edges: [f32; 4],
    /// The rows, the width of the widest, texels per em and how strong it all is.
    words: [f32; 4],
    /// How far they have come up and gone, and a slow wave through the glow.
    time: [f32; 4],
    top: [f32; 4],
    low: [f32; 4],
    /// And the strength of the glow.
    near: [f32; 4],
    far: [f32; 4],
    /// And the strength of the shade.
    deep: [f32; 4],
}

fn uniform(shown: &Shown, view: &View, palette: &Palette, strength: f32, seconds: f32) -> Uniform {
    let picture = &shown.picture;
    let going = shown.going();
    let side = picture.wide / 2.0 + MARGIN;
    let height = picture.half_height() + MARGIN;
    let rise = DRIFT * going;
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

/// What one of the two sets of words is drawn with.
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

    /// `look` is where the player looks: the yaw and pitch of the camera.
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
        let plain = Palette::of(env, custom);
        let palette = self.words.color.map_or(plain, |color| plain.colored(color));
        let hidden = env.bodies_hidden || !env.clouds;
        let strength = 1.0 - (1.0 - IN_RAIN) * env.weather.rain.clamp(0.0, 1.0);
        for (index, slot) in self.slots.iter().enumerate() {
            let shown = self.stage.shown[index].as_ref().filter(|_| !hidden);
            self.drawn[index] = shown.is_some();
            self.holes[index] = shown.map_or(Hole::NONE, |shown| shown.hole(view.size));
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

    /// Over all that is drawn already.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(|pipelines| &pipelines.always, pass);
    }

    /// Only where the sky is to be seen.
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

    /// Where the middle of the words is on the screen, from -1 to 1.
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
        assert_eq!(stage.step(Some(&second), &ahead, GOING / 2.0), None);
        let going = stage.shown[1].as_ref().unwrap().going();
        assert!((going - 0.5).abs() < 1e-3, "{going}");
        assert_eq!(stage.step(Some(&second), &ahead, GOING), None);
        assert!(stage.shown[1].is_none());
        assert_eq!(stage.step(None, &ahead, 0.1), None);
        assert_eq!(stage.step(None, &ahead, GOING), None);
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
    fn words_out_of_sight_come_up_again_where_the_player_looks() {
        let mut stage = Stage::default();
        let line = words(1, 5.0);
        let (ahead, back) = (view(0.0, 0.0), view(180.0, 0.0));
        stage.step(Some(&line), &ahead, 0.1);
        stage.step(Some(&line), &ahead, 2.0);
        assert_eq!(stage.step(Some(&line), &back, LOST / 2.0), None);
        let shown = |stage: &Stage| {
            let shown = stage.shown[stage.current].as_ref().unwrap();
            (shown.place, shown.age)
        };
        assert_eq!(shown(&stage), (ahead.ahead, 2.0 + LOST / 2.0));
        assert_eq!(stage.step(Some(&line), &back, LOST / 2.0), None);
        assert_eq!(shown(&stage), (back.ahead, 0.0));
        stage.step(Some(&line), &back, 0.25);
        assert_eq!(shown(&stage), (back.ahead, 0.25));
    }

    #[test]
    fn clouds_make_room_while_the_words_are_there() {
        let mut shown = Shown {
            picture: words(1, 10.0),
            place: Place::ahead(0.0, 0.0),
            age: 0.0,
            gone: None,
            unseen: 0.0,
        };
        assert_eq!(shown.hole(1.0).open, 0.0);
        shown.age = 2.0;
        let hole = shown.hole(1.0);
        let [x, y, z, half] = hole.ahead;
        assert!(x.abs() < 1e-6 && z < 0.0);
        assert!((y - f32::to_radians(20.0).sin()).abs() < 1e-5, "{y}");
        let far = 1.0 / f32::to_radians(20.0).cos();
        assert!((half - 5.0 * SIZE / far).abs() < 1e-5, "{half}");
        assert_eq!((hole.open, hole.right[0]), (1.0, 1.0));
        shown.gone = Some(GOING);
        assert_eq!(shown.hole(1.0).open, 0.0);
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
        assert_eq!(shown(0.0).em(1.7), SIZE * 1.7);
        assert_eq!(shown(11.0).em(1.5), SIZE * 1.5);
        for size in [1.0, 1.7] {
            let wide = shown(30.0).em(size) * 30.0;
            assert!((wide - WIDEST).abs() < 1e-5, "{size}: {wide}");
        }
    }
}
