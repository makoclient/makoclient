use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use glam::Vec3;
use mako_render::{Camera, MeshQueue, Renderer, backend_candidates, checker_atlas, mesh_sections};
use mako_world::{SectionPos, World};

use crate::terrain::Scene;
use serde_json::{Value, json};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const WARMUP_FRAMES: usize = 120;
const MAX_FAILED_FRAMES: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Off,
    Sync,
    Queued,
}

const BURST_EVERY: usize = 150;
const BURST_SECTIONS: usize = 500;
const QUEUE_BUDGET: std::time::Duration = std::time::Duration::from_millis(2);

pub struct Settings {
    pub stream: Stream,
    pub frames: usize,
    pub radius: i32,
    pub size: (u32, u32),
    pub vsync: bool,
    pub low_latency: bool,
    pub scene: crate::terrain::Scene,
    pub occlusion: bool,
    pub far: Option<u32>,
}

fn camera_at(frame: usize, total: usize, radius: i32, scene: Scene) -> Camera {
    let t = frame as f32 / total as f32 * std::f32::consts::TAU;
    if scene == Scene::Caves {
        let ring = crate::terrain::cave_ring_radius(radius);
        return Camera::new(
            Vec3::new(ring * t.cos(), crate::terrain::CAVE_RING_Y, ring * t.sin()),
            std::f32::consts::PI - t,
            0.0,
        );
    }
    let ring = radius as f32 * 16.0 * 0.6;
    let position = Vec3::new(
        ring * t.cos(),
        104.0 + 8.0 * (t * 2.0).sin(),
        ring * t.sin(),
    );
    Camera::new(
        position,
        std::f32::consts::PI - t,
        -0.3 + 0.15 * (t * 3.0).sin(),
    )
}

struct Gfx {
    window: Arc<Window>,
    renderer: Renderer,
}

struct Run<'a> {
    settings: &'a Settings,
    world: &'a World,
    positions: &'a [SectionPos],
    started: Instant,
    gfx: Option<Gfx>,
    frame_starts: Vec<Instant>,
    failed: usize,
    queue: MeshQueue,
    cursor: usize,
    first_frame_ms: Option<f64>,
    presented: (u64, u64),
    setup: Value,
    lod_drawn: u64,
    lod_triangles: u64,
    lod_end: Option<mako_render::LodStats>,
    draw_calls: u64,
    draw_api_calls: u64,
    visible: u64,
    occluded: u64,
    drawn_quads: u64,
    stats_frames: u64,
    steps: [f64; STEP_NAMES.len()],
    end: Option<Instant>,
    peak_memory: Option<u64>,
    error: Option<anyhow::Error>,
    size_at_start: (u32, u32),
    size_at_end: (u32, u32),
    gpu: Option<mako_render::GpuTimings>,
}

const STEP_NAMES: [&str; 6] = ["acquire", "prepare", "encode", "submit", "present", "wait"];

impl Run<'_> {
    fn create(&mut self, event_loop: &ActiveEventLoop) -> Result<Gfx> {
        let gpu_start = Instant::now();
        let atlas = checker_atlas();
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("Mako benchmark")
                        .with_inner_size(PhysicalSize::new(
                            self.settings.size.0,
                            self.settings.size.1,
                        )),
                )
                .context("cannot create window")?,
        );
        let size = window.inner_size();
        let refresh = window
            .current_monitor()
            .or_else(|| window.available_monitors().next())
            .and_then(|monitor| monitor.refresh_rate_millihertz());
        let mut opened = None;
        for backends in backend_candidates() {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends,
                flags: mako_render::instance_flags(),
                ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window.clone()))
            });
            let surface = instance
                .create_surface(window.clone())
                .context("cannot create surface")?;
            match pollster::block_on(Renderer::new(
                &instance,
                surface,
                (size.width, size.height),
                &atlas,
                self.settings.vsync,
                refresh,
            )) {
                Ok(renderer) => {
                    opened = Some(renderer);
                    break;
                }
                Err(error) => eprintln!("cannot start the {backends:?} renderer: {error}"),
            }
        }
        let Some(mut renderer) = opened else {
            bail!("no graphics backend could start");
        };
        let gpu_init_ms = gpu_start.elapsed().as_secs_f64() * 1e3;

        renderer.set_occlusion_culling(self.settings.occlusion);
        renderer.set_low_latency(self.settings.low_latency);
        renderer.set_gpu_timing(true);
        let mesh_start = Instant::now();
        let meshes = mesh_sections(self.world, self.positions);
        let mesh_ms = mesh_start.elapsed().as_secs_f64() * 1e3;
        let upload_start = Instant::now();
        for (pos, mesh) in meshes {
            renderer.world_mut().update_section(pos, mesh);
        }
        let upload_ms = upload_start.elapsed().as_secs_f64() * 1e3;
        let mut lod_setup = Value::Null;
        if let Some(chunks) = self.settings.far {
            renderer.set_lod_source(Some(Arc::new(crate::terrain::Surface)));
            let near = (self.settings.radius as f32 * 0.4) as u32;
            renderer.set_far_distance(Some(chunks), near, near, mako_render::FarDetail::High);
            let camera = camera_at(
                0,
                WARMUP_FRAMES + self.settings.frames,
                self.settings.radius,
                self.settings.scene,
            );
            let settle_start = Instant::now();
            let settled = renderer.settle_lod(&camera, std::time::Duration::from_secs(600));
            lod_setup = json!({
                "chunks": chunks,
                "settled": settled,
                "settle_wall_ms": settle_start.elapsed().as_secs_f64() * 1e3,
            });
        }
        let info = renderer.adapter_info();
        self.setup = json!({
            "lod": lod_setup,
            "gpu_init_ms": gpu_init_ms,
            "mesh_ms": mesh_ms,
            "mesh_us_per_section": mesh_ms * 1e3 / self.positions.len() as f64,
            "upload_ms": upload_ms,
            "adapter": info.name,
            "backend": format!("{:?}", info.backend),
            "device_type": format!("{:?}", info.device_type),
            "driver": format!("{} {}", info.driver, info.driver_info),
            "present_mode": format!("{:?}", renderer.present_mode()),
            "gpu_timing": renderer.gpu_timing_mode().name(),
        });
        Ok(Gfx { window, renderer })
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let total = WARMUP_FRAMES + self.settings.frames;
        let Some(gfx) = &mut self.gfx else { return };
        let index = self.frame_starts.len();
        let camera = camera_at(index, total, self.settings.radius, self.settings.scene);
        let start = Instant::now();
        if self.settings.stream != Stream::Off && index >= WARMUP_FRAMES {
            if (index - WARMUP_FRAMES).is_multiple_of(BURST_EVERY) {
                let burst: Vec<SectionPos> = (0..BURST_SECTIONS)
                    .map(|i| self.positions[(self.cursor + i) % self.positions.len()])
                    .collect();
                self.cursor += BURST_SECTIONS;
                if self.settings.stream == Stream::Sync {
                    for (pos, mesh) in mesh_sections(self.world, &burst) {
                        gfx.renderer.world_mut().update_section(pos, mesh);
                    }
                } else {
                    self.queue.push(&burst);
                }
            }
            if self.settings.stream == Stream::Queued {
                self.queue.pump(
                    self.world,
                    gfx.renderer.world_mut(),
                    camera.position,
                    QUEUE_BUDGET,
                );
            }
        }
        if !gfx.renderer.render(&camera) {
            self.failed += 1;
            if self.failed > MAX_FAILED_FRAMES {
                self.error = Some(anyhow::anyhow!(
                    "the surface refused {MAX_FAILED_FRAMES} frames"
                ));
                event_loop.exit();
            }
            return;
        }
        if self.first_frame_ms.is_none() {
            self.first_frame_ms = Some(self.started.elapsed().as_secs_f64() * 1e3);
            self.size_at_start = gfx.renderer.size();
        }
        if index + 1 == WARMUP_FRAMES {
            self.presented.0 = gfx.renderer.presented_frames();
            gfx.renderer.reset_gpu_timings();
        }
        if index >= WARMUP_FRAMES {
            let stats = gfx.renderer.world().stats();
            self.draw_calls += u64::from(stats.draw_calls);
            self.draw_api_calls += u64::from(stats.draw_api_calls);
            self.visible += u64::from(stats.visible_sections);
            self.occluded += u64::from(stats.occluded_sections);
            self.drawn_quads += stats.drawn_quads;
            self.stats_frames += 1;
            let lod = gfx.renderer.lod_stats();
            self.lod_drawn += u64::from(lod.drawn_tiles);
            self.lod_triangles += lod.drawn_triangles;
            self.lod_end = Some(lod);
            let t = gfx.renderer.last_timings();
            for (sum, d) in self
                .steps
                .iter_mut()
                .zip([t.acquire, t.prepare, t.encode, t.submit, t.present, t.wait])
            {
                *sum += d.as_secs_f64() * 1e6;
            }
        }
        self.frame_starts.push(start);
        if self.frame_starts.len() == total {
            self.end = Some(Instant::now());
            self.presented.1 = gfx.renderer.presented_frames();
            self.size_at_end = gfx.renderer.size();
            self.peak_memory = mako_sysmem::peak_memory();
            self.gpu = Some(gfx.renderer.gpu_timings());
            event_loop.exit();
        }
    }
}

impl ApplicationHandler for Run<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        match self.create(event_loop) {
            Ok(gfx) => self.gfx = Some(gfx),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.error = Some(anyhow::anyhow!("window closed during the run"));
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(gfx) = &mut self.gfx {
                    gfx.renderer.resize(size.width, size.height);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.frame(event_loop);
        if let Some(gfx) = &self.gfx {
            gfx.window.request_redraw();
        }
    }
}

fn gpu_json(gpu: &mako_render::GpuTimings) -> Value {
    json!({
        "mode": gpu.mode.name(),
        "frames": gpu.frames,
        "skipped_frames": gpu.skipped_frames,
        "avg_frame_ms": gpu.avg_frame_ms,
        "max_frame_ms": gpu.max_frame_ms,
        "passes": gpu
            .sections
            .iter()
            .map(|pass| (pass.name.to_string(), json!({"avg_ms": pass.avg_ms, "max_ms": pass.max_ms})))
            .collect::<serde_json::Map<_, _>>(),
    })
}

fn low(sorted_desc: &[f64], fraction: f64) -> f64 {
    let count = ((sorted_desc.len() as f64 * fraction).ceil() as usize).max(1);
    let mean = sorted_desc[..count].iter().sum::<f64>() / count as f64;
    1000.0 / mean
}

pub fn run(
    settings: &Settings,
    world: &World,
    positions: &[SectionPos],
    started: Instant,
) -> Result<Value> {
    let event_loop = EventLoop::new().context("cannot create the event loop")?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = Run {
        settings,
        world,
        positions,
        started,
        gfx: None,
        frame_starts: Vec::new(),
        failed: 0,
        queue: MeshQueue::default(),
        cursor: 0,
        first_frame_ms: None,
        presented: (0, 0),
        setup: Value::Null,
        lod_drawn: 0,
        lod_triangles: 0,
        lod_end: None,
        draw_calls: 0,
        draw_api_calls: 0,
        visible: 0,
        occluded: 0,
        drawn_quads: 0,
        stats_frames: 0,
        steps: [0.0; STEP_NAMES.len()],
        end: None,
        peak_memory: None,
        error: None,
        size_at_start: (0, 0),
        size_at_end: (0, 0),
        gpu: None,
    };
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.error {
        return Err(error);
    }
    let Some(end) = app.end else {
        bail!("the run ended before all frames were drawn");
    };

    let mut times: Vec<f64> = app.frame_starts[WARMUP_FRAMES..]
        .windows(2)
        .map(|w| (w[1] - w[0]).as_secs_f64() * 1e3)
        .collect();
    times.push((end - app.frame_starts[app.frame_starts.len() - 1]).as_secs_f64() * 1e3);
    let total_ms: f64 = times.iter().sum();
    let mut by_time: Vec<(usize, f64)> = times.iter().copied().enumerate().collect();
    by_time.sort_by(|a, b| b.1.total_cmp(&a.1));
    by_time.truncate(30);
    let mut slowest: Vec<Value> = by_time.iter().map(|&(i, ms)| json!([i, ms])).collect();
    slowest.sort_by_key(|v| v[0].as_u64());
    let frames = times.len() as f64;
    let mut sorted = times;
    sorted.sort_by(|a, b| b.total_cmp(a));
    let stats_frames = app.stats_frames.max(1) as f64;

    Ok(json!({
        "frames": frames,
        "warmup_frames": WARMUP_FRAMES,
        "vsync": settings.vsync,
        "low_latency": settings.low_latency,
        "scene": settings.scene.name(),
        "stream": format!("{:?}", settings.stream),
        "occlusion": settings.occlusion,
        "resolution_start": [app.size_at_start.0, app.size_at_start.1],
        "resolution_end": [app.size_at_end.0, app.size_at_end.1],
        "avg_fps": frames / (total_ms / 1e3),
        "presented_fps": app.presented.1.saturating_sub(app.presented.0) as f64 / (total_ms / 1e3),
        "low_1pct_fps": low(&sorted, 0.01),
        "low_0_1pct_fps": low(&sorted, 0.001),
        "frame_ms_avg": total_ms / frames,
        "frame_ms_p99": sorted[(sorted.len() as f64 * 0.01) as usize],
        "frame_ms_max": sorted[0],
        "slowest_frames": slowest,
        "startup_to_first_frame_ms": app.first_frame_ms,
        "peak_rss_mb": app.peak_memory.map(crate::mebibytes),
        "avg_draw_calls": app.draw_calls as f64 / stats_frames,
        "avg_draw_api_calls": app.draw_api_calls as f64 / stats_frames,
        "avg_visible_sections": app.visible as f64 / stats_frames,
        "avg_occluded_sections": app.occluded as f64 / stats_frames,
        "avg_drawn_quads": app.drawn_quads as f64 / stats_frames,
        "avg_step_us": STEP_NAMES
            .iter()
            .zip(app.steps)
            .map(|(name, sum)| (name.to_string(), json!(sum / stats_frames)))
            .collect::<serde_json::Map<_, _>>(),
        "setup": app.setup,
        "gpu": app.gpu.as_ref().filter(|gpu| gpu.frames > 0).map(gpu_json),
        "lod": app.lod_end.map(|lod| json!({
            "resident_tiles": lod.resident_tiles,
            "gpu_mb": lod.gpu_bytes as f64 / 1048576.0,
            "quads": lod.quads,
            "avg_drawn_tiles": app.lod_drawn as f64 / stats_frames,
            "avg_drawn_triangles": app.lod_triangles as f64 / stats_frames,
            "built_tiles": lod.built_tiles,
            "build_cpu_ms": lod.build_time.as_secs_f64() * 1e3,
        })),
    }))
}

pub fn world_for(settings: &Settings) -> (World, Vec<SectionPos>, f64) {
    let start = Instant::now();
    let world = crate::terrain::generate(settings.radius, settings.scene);
    let ms = start.elapsed().as_secs_f64() * 1e3;
    let positions = crate::terrain::section_positions(&world);
    (world, positions, ms)
}

#[cfg(test)]
mod tests {
    use mako_render::Frustum;
    use mako_render::mesher::FACE_SLOTS;
    use mako_render::occlusion::Occlusion;
    use mako_render::visibility::{facing_mask, for_each_run, layout_mask, layout_position};

    use super::*;

    fn direction_order(pass: usize, counts: &[u32; FACE_SLOTS]) -> [u32; FACE_SLOTS] {
        std::array::from_fn(|slot| counts[layout_position(pass, slot)])
    }

    #[test]
    fn draw_counts_on_the_bench_hills_scene() {
        let radius = 12;
        let world = crate::terrain::generate(radius, Scene::Hills);
        let positions = crate::terrain::section_positions(&world);
        let meshes = mesh_sections(&world, &positions);
        let mut occlusion = Occlusion::default();
        for (pos, mesh) in &meshes {
            occlusion.record(*pos, mesh.connectivity);
        }
        let meshes: Vec<_> = meshes.into_iter().filter(|(_, m)| !m.is_empty()).collect();
        let total = WARMUP_FRAMES + 3000;
        let frames = 64;
        let mut before = [0u64; 3];
        let mut after = [0u64; 3];
        let mut visible = 0u64;
        for i in 0..frames {
            let camera = camera_at(i * total / frames, total, radius, Scene::Hills);
            let eye = camera.position;
            let frustum = Frustum::from_view_proj(&camera.view_proj(1280.0 / 720.0));
            let reached = occlusion.flood(eye);
            for (pos, mesh) in &meshes {
                let min = Vec3::new(pos.x as f32, pos.y as f32, pos.z as f32) * 16.0;
                let max = min + Vec3::splat(16.0);
                if !frustum.intersects_aabb(min, max) || reached.is_some_and(|r| !r.contains(*pos))
                {
                    continue;
                }
                visible += 1;
                let mask = facing_mask(eye, min, max);
                let passes = mesh.face_counts.iter().zip(&mut after).zip(&mut before);
                for (pass, ((counts, after), before)) in passes.enumerate() {
                    for_each_run(counts, layout_mask(pass, mask), |_, _| *after += 1);
                    let old = direction_order(pass, counts);
                    for_each_run(&old, mask, |_, _| *before += 1);
                }
            }
        }
        let per_frame = |v: u64| v as f64 / frames as f64;
        println!(
            "hills radius {radius}: {:.0} visible sections per frame; draws per frame (opaque, cutout, translucent) by direction order {:?}, new order {:?}",
            per_frame(visible),
            before.map(per_frame),
            after.map(per_frame),
        );
        assert!(visible > 0);
        assert!(after.iter().zip(&before).all(|(a, b)| a <= b));
        assert!(after.iter().sum::<u64>() * 10 < before.iter().sum::<u64>() * 9);
    }
}
