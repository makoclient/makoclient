use std::sync::OnceLock;

use glam::Vec3;
use mako_render::Frustum;
use mako_render::world_renderer::WorldStats;
use mako_world::blocks::block_def;
use mako_world::{BlockState, Entity, EntityKind, OBJECT_ITEM, World, mob_size, object_size};

use crate::app::block_outline;
use crate::block_properties::{Property, properties};
use crate::hud::HudInfo;

pub const VERSION: &str = "Minecraft 1.8.9 (Mako Client)";
pub const MEGABYTE: u64 = 1024 * 1024;
#[cfg(target_os = "linux")]
const PAGE_BYTES: u64 = 4096;
const PLAYER_BOX: (f32, f32) = (0.6, 1.8);
const SMALL_BOX: (f32, f32) = (0.5, 0.5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub block: [i32; 3],
    pub state: BlockState,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SectionCounts {
    pub visible: u32,
    pub total: u32,
    pub culled: u32,
    pub occluded: u32,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct WorldInfo {
    pub entities_rendered: usize,
    pub block_entities: usize,
    pub items: usize,
    pub light: Option<(u8, u8)>,
    pub biome: u8,
    pub target: Option<Target>,
    pub properties: Vec<Property>,
    pub local_difficulty: Option<(f32, u64)>,
}

#[derive(Debug)]
pub struct System {
    pub cpu: String,
    pub cores: usize,
    pub ram: Option<u64>,
}

#[derive(Debug, Default, Clone)]
pub struct DebugInfo {
    pub target_fps: Option<u32>,
    pub chunk_updates: usize,
    pub sections: SectionCounts,
    pub particles: usize,
    pub display: (u32, u32),
    pub gpu: Option<(String, String)>,
    pub process_memory: Option<u64>,
    pub system: Option<&'static System>,
    pub world: WorldInfo,
}

pub struct DebugSample<'a> {
    pub world: &'a World,
    pub feet: [f64; 3],
    pub eye: [f64; 3],
    pub look: (f32, f32),
    pub frustum: &'a Frustum,
    pub stats: WorldStats,
    pub particles: usize,
    pub chunk_updates: usize,
    pub target_fps: Option<u32>,
    pub display: (u32, u32),
    pub gpu: Option<(String, String)>,
    pub local_difficulty: Option<(f32, u64)>,
}

impl DebugInfo {
    pub fn sample(sample: DebugSample) -> Self {
        let stats = sample.stats;
        let world = world_info(&sample);
        Self {
            target_fps: sample.target_fps,
            chunk_updates: sample.chunk_updates,
            sections: SectionCounts {
                visible: stats.visible_sections,
                total: stats.sections,
                culled: stats.culled_sections,
                occluded: stats.occluded_sections,
            },
            particles: sample.particles,
            display: sample.display,
            gpu: sample.gpu,
            process_memory: process_memory(),
            system: Some(system()),
            world,
        }
    }
}

fn world_info(sample: &DebugSample) -> WorldInfo {
    let world = sample.world;
    let [x, y, z] = sample.feet.map(|v| v.floor() as i32);
    let (yaw, pitch) = sample.look;
    let target = block_outline(
        world,
        sample.eye,
        (yaw, pitch),
        false,
        None,
        &mut Vec::new(),
    )
    .map(|(min, max)| {
        let center = (min + max) * 0.5;
        let block = [center.x, center.y, center.z].map(|v| v.floor() as i32);
        Target {
            block,
            state: world.block(block[0], block[1], block[2]),
        }
    });
    let block_properties = target
        .map(|target| {
            let [bx, by, bz] = target.block;
            properties(target.state, target.block, |dx, dy, dz| {
                world.block(bx + dx, by + dy, bz + dz)
            })
        })
        .unwrap_or_default();
    let mut counts = WorldInfo {
        block_entities: world.tiles.len(),
        biome: world.biome_at(x, z),
        light: Some((world.sky_light_at(x, y, z), world.block_light_at(x, y, z))),
        target,
        properties: block_properties,
        local_difficulty: sample.local_difficulty,
        ..WorldInfo::default()
    };
    for (_, entity) in world.entities.iter() {
        if matches!(entity.kind, EntityKind::Object { kind, .. } if kind == OBJECT_ITEM) {
            counts.items += 1;
        }
        let (min, max) = hitbox_bounds(entity, glam::IVec3::ZERO);
        if sample.frustum.intersects_aabb(min, max) {
            counts.entities_rendered += 1;
        }
    }
    counts
}

pub fn hitbox_size(entity: &Entity) -> (f32, f32) {
    let size = match entity.kind {
        EntityKind::Player { .. } => return PLAYER_BOX,
        EntityKind::Mob { kind } => mob_size(kind),
        EntityKind::Object { kind, .. } => object_size(kind),
        EntityKind::Painting { .. } | EntityKind::XpOrb { .. } => None,
    };
    size.map_or(SMALL_BOX, |size| (size.width, size.height))
}

/// The entity's hitbox relative to `origin` (zero for world positions),
/// subtracted in f64 so the box keeps its precision far from 0,0.
pub fn hitbox_bounds(entity: &Entity, origin: glam::IVec3) -> (Vec3, Vec3) {
    let (x, y, z) = entity.pos.to_blocks();
    let (width, height) = hitbox_size(entity);
    let center = (glam::DVec3::new(x, y, z) - origin.as_dvec3()).as_vec3();
    let half = Vec3::new(width / 2.0, 0.0, width / 2.0);
    (center - half, center + half + Vec3::Y * height)
}

pub fn system() -> &'static System {
    static SYSTEM: OnceLock<System> = OnceLock::new();
    SYSTEM.get_or_init(|| System {
        cpu: cpu_name(),
        cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
        ram: total_ram(),
    })
}

fn cpu_name() -> String {
    let from_cpuinfo = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("model name"))
                .and_then(|rest| rest.split_once(':'))
                .map(|(_, name)| name.trim().to_string())
        });
    from_cpuinfo
        .or_else(|| std::env::var("PROCESSOR_IDENTIFIER").ok())
        .unwrap_or_else(|| "unknown".into())
}

fn total_ram() -> Option<u64> {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
        return mako_sysmem::total_memory();
    };
    let kilobytes: u64 = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kilobytes * 1024)
}

pub fn process_memory() -> Option<u64> {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    thread_local! {
        static CACHE: Cell<Option<(Instant, Option<u64>)>> = const { Cell::new(None) };
    }
    CACHE.with(|cell| {
        let now = Instant::now();
        if let Some((at, value)) = cell.get()
            && now.duration_since(at) < Duration::from_millis(250)
        {
            return value;
        }
        let value = read_process_memory();
        cell.set(Some((now, value)));
        value
    })
}

fn read_process_memory() -> Option<u64> {
    #[cfg(target_os = "linux")]
    if let Ok(text) = std::fs::read_to_string("/proc/self/statm") {
        let resident: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
        return Some(resident * PAGE_BYTES);
    }
    mako_sysmem::process_memory()
}

pub fn facing_name(yaw: f32) -> &'static str {
    let yaw = yaw.rem_euclid(360.0);
    match ((yaw + 45.0) / 90.0) as i32 % 4 {
        0 => "south (Towards positive Z)",
        1 => "west (Towards negative X)",
        2 => "north (Towards negative Z)",
        _ => "east (Towards positive X)",
    }
}

pub fn wrap_degrees(value: f32) -> f32 {
    let v = value.rem_euclid(360.0);
    if v >= 180.0 { v - 360.0 } else { v }
}

pub fn fps_line(drawn: u32, shown: u32, chunk_updates: usize, target: Option<u32>) -> String {
    let target = target.map_or_else(|| "inf".to_string(), |fps| fps.to_string());
    format!("{drawn} fps, {shown} presented ({chunk_updates} chunk updates) T: {target}")
}

pub fn chunk_line(block: [i32; 3]) -> String {
    let [x, y, z] = block;
    format!(
        "Chunk: {} {} {} in {} {} {}",
        x.rem_euclid(16),
        y.rem_euclid(16),
        z.rem_euclid(16),
        x.div_euclid(16),
        y.div_euclid(16),
        z.div_euclid(16)
    )
}

pub fn light_line(sky: u8, block: u8) -> String {
    format!("Light: {} ({sky} sky, {block} block)", sky.max(block))
}

pub fn local_difficulty(difficulty: u8, world_time: u64, inhabited: u64, moon_phase: u32) -> f32 {
    if difficulty == 0 {
        return 0.0;
    }
    const MOON_FACTORS: [f32; 8] = [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75];
    let clamp = |value: f32, max: f32| value.clamp(0.0, max);
    let age = clamp((world_time as f32 + -72000.0) / 1440000.0, 1.0) * 0.25;
    let moon = MOON_FACTORS[moon_phase as usize % 8];
    let mut extra =
        clamp(inhabited as f32 / 3600000.0, 1.0) * if difficulty == 3 { 1.0 } else { 0.75 };
    extra += clamp(moon * 0.25, age);
    if difficulty == 1 {
        extra *= 0.5;
    }
    f32::from(difficulty) * (0.75 + age + extra)
}

pub fn property_line(key: &str, value: &str) -> String {
    match value {
        "true" => format!("{key}: \u{a7}a{value}"),
        "false" => format!("{key}: \u{a7}c{value}"),
        _ => format!("{key}: {value}"),
    }
}

pub fn local_difficulty_line(difficulty: f32, day: u64) -> String {
    let hundredths = (f64::from(difficulty) * 100.0).round() as u64;
    format!(
        "Local Difficulty: {}.{:02} (Day {day})",
        hundredths / 100,
        hundredths % 100
    )
}

pub fn memory_line(process: Option<u64>, ram: Option<u64>) -> String {
    match (process, ram) {
        (Some(used), Some(total)) if total > 0 => format!(
            "Mem: {}% {}/{}MB",
            used * 100 / total,
            used / MEGABYTE,
            total / MEGABYTE
        ),
        _ => "Mem: unknown".into(),
    }
}

pub fn biome_name(id: u8) -> &'static str {
    match id {
        0 => "Ocean",
        1 => "Plains",
        2 => "Desert",
        3 => "Extreme Hills",
        4 => "Forest",
        5 => "Taiga",
        6 => "Swampland",
        7 => "River",
        8 => "Hell",
        9 => "The End",
        10 => "Frozen Ocean",
        11 => "Frozen River",
        12 => "Ice Plains",
        13 => "Ice Mountains",
        14 => "Mushroom Island",
        15 => "Mushroom Island Shore",
        16 => "Beach",
        17 => "Desert Hills",
        18 => "Forest Hills",
        19 => "Taiga Hills",
        20 => "Extreme Hills Edge",
        21 => "Jungle",
        22 => "Jungle Hills",
        23 => "Jungle Edge",
        24 => "Deep Ocean",
        25 => "Stone Beach",
        26 => "Cold Beach",
        27 => "Birch Forest",
        28 => "Birch Forest Hills",
        29 => "Roofed Forest",
        30 => "Cold Taiga",
        31 => "Cold Taiga Hills",
        32 => "Mega Taiga",
        33 => "Mega Taiga Hills",
        34 => "Extreme Hills+",
        35 => "Savanna",
        36 => "Savanna Plateau",
        37 => "Mesa",
        38 => "Mesa Plateau F",
        39 => "Mesa Plateau",
        127 => "Void",
        129 => "Sunflower Plains",
        130 => "Desert M",
        131 => "Extreme Hills M",
        132 => "Flower Forest",
        133 => "Taiga M",
        134 => "Swampland M",
        140 => "Ice Plains Spikes",
        149 => "Jungle M",
        151 => "Jungle Edge M",
        155 => "Birch Forest M",
        156 => "Birch Forest Hills M",
        157 => "Roofed Forest M",
        158 => "Cold Taiga M",
        160 => "Redwood Taiga",
        161 => "Redwood Taiga Hills",
        162 => "Extreme Hills+ M",
        163 => "Savanna M",
        164 => "Savanna Plateau M",
        165 => "Mesa (Bryce)",
        166 => "Mesa Plateau F M",
        167 => "Mesa Plateau M",
        _ => "Unknown",
    }
}

pub fn left(info: &HudInfo) -> Vec<String> {
    let debug = &info.debug;
    let sections = debug.sections;
    let mut lines = vec![
        VERSION.to_string(),
        fps_line(
            info.fps,
            info.fps_shown,
            debug.chunk_updates,
            debug.target_fps,
        ),
        format!(
            "C: {}/{} (culled {}, occluded {})",
            sections.visible, sections.total, sections.culled, sections.occluded
        ),
        format!(
            "E: {}/{}, B: {}, I: {}",
            debug.world.entities_rendered,
            info.entities,
            debug.world.block_entities,
            debug.world.items
        ),
        format!("P: {}", debug.particles),
        format!("Chunk cache: {}", info.chunks),
        String::new(),
    ];
    if let Some((x, y, z)) = info.position.filter(|_| !info.reduced_debug) {
        let world = &debug.world;
        let block = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
        lines.push(format!("XYZ: {x:.3} / {y:.5} / {z:.3}"));
        lines.push(format!("Block: {} {} {}", block[0], block[1], block[2]));
        lines.push(chunk_line(block));
        lines.push(format!(
            "Facing: {} ({:.1} / {:.1})",
            facing_name(info.yaw),
            wrap_degrees(info.yaw),
            info.pitch
        ));
        lines.push(format!("Biome: {}", biome_name(world.biome)));
        if let Some((sky, light)) = world.light {
            lines.push(light_line(sky, light));
        }
        if let Some((difficulty, day)) = world.local_difficulty {
            lines.push(local_difficulty_line(difficulty, day));
        }
        if let Some(target) = world.target {
            let [x, y, z] = target.block;
            lines.push(format!("Looking at: {x} {y} {z}"));
        }
    }
    if info.flying {
        lines.push("Flying".to_string());
    }
    lines
}

pub fn right(info: &HudInfo) -> Vec<String> {
    let debug = &info.debug;
    let mut lines = vec![memory_line(
        debug.process_memory,
        debug.system.and_then(|s| s.ram),
    )];
    lines.push(String::new());
    lines.push(match debug.system {
        Some(system) => format!("CPU: {}x {}", system.cores, system.cpu),
        None => "CPU: unknown".into(),
    });
    lines.push(String::new());
    let (width, height) = debug.display;
    lines.push(format!("Display: {width}x{height}"));
    lines.push(match &debug.gpu {
        Some((name, backend)) => format!("GPU: {name} ({backend})"),
        None => "GPU: unknown".into(),
    });
    lines.push(String::new());
    if let Some(target) = debug.world.target {
        let block = block_def(target.state.id());
        lines.push(format!("minecraft:{}", block.name));
        for (key, value) in &debug.world.properties {
            lines.push(property_line(key, value));
        }
        lines.push(String::new());
    }
    if let Some(server) = &info.server {
        lines.push(format!("Server: {server}"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_hitboxes_relative_to_the_origin_match_those_at_zero() {
        let player = |x: f64, z: f64| {
            let pos = mako_world::FixedPos {
                x: (x * 32.0).round() as i32,
                y: 93 * 32,
                z: (z * 32.0).round() as i32,
            };
            Entity::new(EntityKind::Player { uuid: 1 }, pos, 0, 0)
        };
        let near = hitbox_bounds(&player(0.406_25, 0.781_25), glam::IVec3::new(-2, 94, 3));
        let far = hitbox_bounds(
            &player(898_700.406_25, 898_745.781_25),
            glam::IVec3::new(898_698, 94, 898_748),
        );
        for (a, b) in [(near.0, far.0), (near.1, far.1)] {
            assert!((a - b).abs().max_element() < 1e-3, "{a} vs {b}");
        }
    }

    fn info(yaw: f32, pitch: f32, position: (f64, f64, f64)) -> HudInfo {
        HudInfo {
            fps: 144,
            fps_shown: 120,
            position: Some(position),
            yaw,
            pitch,
            ..HudInfo::default()
        }
    }

    #[test]
    fn facing_names_follow_the_yaw_quadrants() {
        assert_eq!(facing_name(0.0), "south (Towards positive Z)");
        assert_eq!(facing_name(90.0), "west (Towards negative X)");
        assert_eq!(facing_name(180.0), "north (Towards negative Z)");
        assert_eq!(facing_name(270.0), "east (Towards positive X)");
        assert_eq!(facing_name(-90.0), "east (Towards positive X)");
        assert_eq!(facing_name(44.0), "south (Towards positive Z)");
        assert_eq!(facing_name(46.0), "west (Towards negative X)");
        assert_eq!(facing_name(315.0), "south (Towards positive Z)");
    }

    #[test]
    fn degrees_wrap_like_the_debug_screen() {
        assert_eq!(wrap_degrees(190.0), -170.0);
        assert_eq!(wrap_degrees(-190.0), 170.0);
        assert_eq!(wrap_degrees(45.0), 45.0);
    }

    #[test]
    fn chunk_line_uses_euclidean_coordinates_for_negative_blocks() {
        assert_eq!(chunk_line([0, 64, 0]), "Chunk: 0 0 0 in 0 4 0");
        assert_eq!(chunk_line([-1, -1, -17]), "Chunk: 15 15 15 in -1 -1 -2");
        assert_eq!(chunk_line([-16, 0, 31]), "Chunk: 0 0 15 in -1 0 1");
    }

    #[test]
    fn light_line_shows_the_brighter_of_sky_and_block_light() {
        assert_eq!(light_line(15, 0), "Light: 15 (15 sky, 0 block)");
        assert_eq!(light_line(0, 13), "Light: 13 (0 sky, 13 block)");
        assert_eq!(light_line(4, 4), "Light: 4 (4 sky, 4 block)");
    }

    #[test]
    fn fps_line_shows_the_frame_rate_target_and_chunk_updates() {
        assert_eq!(
            fps_line(9715, 939, 3, Some(260)),
            "9715 fps, 939 presented (3 chunk updates) T: 260"
        );
        assert_eq!(
            fps_line(144, 120, 0, None),
            "144 fps, 120 presented (0 chunk updates) T: inf"
        );
    }

    #[test]
    fn memory_line_reports_percent_and_megabytes() {
        assert_eq!(
            memory_line(Some(512 * MEGABYTE), Some(4096 * MEGABYTE)),
            "Mem: 12% 512/4096MB"
        );
        assert_eq!(memory_line(None, Some(4096 * MEGABYTE)), "Mem: unknown");
    }

    #[test]
    fn position_lines_use_the_chunk_of_negative_coordinates() {
        let lines = left(&info(0.0, 0.0, (-0.5, 64.0, -16.25)));
        assert!(lines.contains(&"XYZ: -0.500 / 64.00000 / -16.250".to_string()));
        assert!(lines.contains(&"Block: -1 64 -17".to_string()));
        assert!(lines.contains(&"Chunk: 15 0 15 in -1 4 -2".to_string()));
        assert!(lines.contains(&"Facing: south (Towards positive Z) (0.0 / 0.0)".to_string()));
    }

    #[test]
    fn reduced_debug_info_hides_every_position_line() {
        let mut hidden = info(0.0, 0.0, (1.0, 2.0, 3.0));
        hidden.reduced_debug = true;
        let lines = left(&hidden);
        assert!(!lines.iter().any(|line| line.starts_with("XYZ")));
        assert!(!lines.iter().any(|line| line.starts_with("Biome")));
    }

    #[test]
    fn left_side_follows_the_vanilla_order() {
        let mut shown = info(0.0, 0.0, (1.0, 64.0, 1.0));
        shown.debug.world.light = Some((15, 0));
        shown.debug.world.biome = 1;
        let lines = left(&shown);
        assert_eq!(lines[0], VERSION);
        assert!(lines[1].starts_with("144 fps, 120 presented"));
        assert!(lines[2].starts_with("C: "));
        assert!(lines[3].starts_with("E: "));
        assert_eq!(lines[6], "");
        assert_eq!(lines[7], "XYZ: 1.000 / 64.00000 / 1.000");
        assert_eq!(lines[10], "Facing: south (Towards positive Z) (0.0 / 0.0)");
        assert_eq!(lines[11], "Biome: Plains");
        assert_eq!(lines[12], "Light: 15 (15 sky, 0 block)");
    }

    #[test]
    fn local_difficulty_follows_the_vanilla_formula() {
        assert_eq!(local_difficulty(2, 0, 0, 0), 1.5);
        assert_eq!(local_difficulty(0, 9_999_999, 9_999_999, 0), 0.0);
        assert_eq!(local_difficulty(3, 0, 0, 0), 2.25);
        assert_eq!(local_difficulty(1, 0, 0, 0), 0.75);
        let fresh = local_difficulty(2, 24_000, 0, 0);
        assert_eq!(fresh, 1.5);
        let full = local_difficulty(3, 1_512_000, 3_600_000, 0);
        assert_eq!(full, 6.75);
        let normal_full = local_difficulty(2, 1_512_000, 3_600_000, 0);
        assert_eq!(normal_full, 4.0);
    }

    #[test]
    fn local_difficulty_line_rounds_to_hundredths() {
        assert_eq!(
            local_difficulty_line(1.5, 0),
            "Local Difficulty: 1.50 (Day 0)"
        );
        assert_eq!(
            local_difficulty_line(3.126, 12),
            "Local Difficulty: 3.13 (Day 12)"
        );
    }

    #[test]
    fn boolean_properties_are_green_or_red() {
        assert_eq!(property_line("open", "true"), "open: \u{a7}atrue");
        assert_eq!(property_line("open", "false"), "open: \u{a7}cfalse");
        assert_eq!(property_line("facing", "north"), "facing: north");
    }

    #[test]
    fn biome_names_fall_back_to_unknown() {
        assert_eq!(biome_name(35), "Savanna");
        assert_eq!(biome_name(200), "Unknown");
    }
}
