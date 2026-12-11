//! Terrain shape of whole chunks: density at cell corners, interpolation to blocks, then
//! `default_block` where the density is positive, `default_fluid` below sea level, air above.
//!
//! Cell size is `size_horizontal * 4` by `size_vertical * 4` blocks (Minecraft Wiki, "Density
//! function", `interpolated`). Without aquifers the fluid rule is the plain sea level fill; the
//! oracle stage S0 (aquifers off) checks it.

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use super::data::{WorldgenData, full_id};
use super::density::{CellPos, ColumnPos, Eval, Mode, NodeId, Options, Program};

pub const AIR: u8 = 0;
pub const SOLID: u8 = 1;
pub const FLUID: u8 = 2;
pub const LAVA: u8 = 3;

/// Block state as the oracle writes it: `minecraft:name` or `minecraft:name[key=value,...]`
/// with the properties sorted by key.
fn state_string(v: Option<&Value>) -> String {
    let Some(v) = v else {
        return "minecraft:air".into();
    };
    let name = v
        .get("Name")
        .and_then(Value::as_str)
        .map(full_id)
        .unwrap_or_else(|| "minecraft:air".into());
    let mut props: Vec<(String, String)> = v
        .get("Properties")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default();
    if props.is_empty() {
        return name;
    }
    props.sort();
    let inner: Vec<String> = props.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{name}[{}]", inner.join(","))
}

pub struct ShapeGenerator {
    program: Program,
    final_density: NodeId,
    pub min_y: i32,
    pub height: i32,
    cell_width: i32,
    cell_height: i32,
    pub sea_level: i32,
    pub aquifers_enabled: bool,
    pub default_block: String,
    pub default_fluid: String,
    /// Lava instead of the default fluid at and below this Y when aquifers are off. Measured with
    /// the oracle, stage S0 (run 48696548520, seeds 0 and "mako"): every non-solid block from
    /// Y -64 to -55 is lava, from -54 to 62 water, air above.
    pub lava_at_or_below: Option<i32>,
}

impl ShapeGenerator {
    pub fn new(
        data: &WorldgenData,
        settings: &str,
        seed: i64,
        options: Options,
    ) -> Result<Self, String> {
        let settings_id = full_id(settings);
        let s = data
            .noise_settings
            .get(&settings_id)
            .ok_or_else(|| format!("no noise settings {settings_id}"))?;
        let noise = s.get("noise").ok_or("noise settings without noise")?;
        let int = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_i64)
                .map(|n| n as i32)
                .ok_or_else(|| format!("missing {k}"))
        };
        let router = s.get("noise_router").ok_or("no noise_router")?;
        let final_json = router.get("final_density").ok_or("no final_density")?;
        let (program, roots) = Program::compile(data, seed, options, &[final_json])?;
        Ok(Self {
            program,
            final_density: roots[0],
            min_y: int(noise, "min_y")?,
            height: int(noise, "height")?,
            cell_width: int(noise, "size_horizontal")? * 4,
            cell_height: int(noise, "size_vertical")? * 4,
            sea_level: int(s, "sea_level")?,
            aquifers_enabled: s
                .get("aquifers_enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            default_block: state_string(s.get("default_block")),
            default_fluid: state_string(s.get("default_fluid")),
            lava_at_or_below: Some(-55),
        })
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    pub fn new_eval(&self) -> Eval {
        Eval::new(&self.program)
    }

    /// Number of blocks in one chunk column.
    pub fn column_len(&self) -> usize {
        16 * 16 * self.height as usize
    }

    /// Final density at one block, without chunk caches (slow; for probes and tests).
    pub fn density_at(&self, e: &mut Eval, x: i32, y: i32, z: i32) -> f64 {
        e.mode = Mode::Direct;
        e.start_chunk(x & !15, z & !15);
        e.next_point();
        self.program.eval(self.final_density, e, x, y, z)
    }

    fn corner_counts(&self) -> (usize, usize, usize) {
        let corners_xz = (16 / self.cell_width) as usize + 1;
        (
            corners_xz,
            (self.height / self.cell_height) as usize + 1,
            corners_xz,
        )
    }

    /// Pass 1: every interpolated input at every cell corner of chunk (cx, cz).
    pub fn prepare_chunk(&self, cx: i32, cz: i32, e: &mut Eval) {
        let (x0, z0) = (cx * 16, cz * 16);
        let (cw, ch) = (self.cell_width, self.cell_height);
        let (corners_x, corners_y, corners_z) = self.corner_counts();
        e.start_chunk(x0, z0);
        let slots = self.program.interpolated.len();
        let total = corners_x * corners_y * corners_z;
        for corners in &mut e.corners {
            corners.clear();
            corners.resize(total, 0.0);
        }
        e.mode = Mode::Direct;
        for ix in 0..corners_x {
            for iz in 0..corners_z {
                for iy in 0..corners_y {
                    e.next_point();
                    let x = x0 + ix as i32 * cw;
                    let y = self.min_y + iy as i32 * ch;
                    let z = z0 + iz as i32 * cw;
                    let i = (ix * corners_z + iz) * corners_y + iy;
                    for slot in 0..slots {
                        let node = self.program.interpolated[slot];
                        let input = match &self.program.nodes[node as usize] {
                            super::density::Node::Interpolated { input, .. } => *input,
                            _ => node,
                        };
                        let v = self.program.eval(input, e, x, y, z);
                        e.corners[slot][i] = v;
                    }
                }
            }
        }
    }

    /// Pass 2 for one column (lx, lz) of the chunk last given to [`Self::prepare_chunk`]:
    /// the final density of every block from `min_y` up.
    pub fn column_density(
        &self,
        cx: i32,
        cz: i32,
        lx: i32,
        lz: i32,
        e: &mut Eval,
        out: &mut [f64],
    ) {
        let (cw, ch) = (self.cell_width, self.cell_height);
        let (corners_x, corners_y, corners_z) = self.corner_counts();
        e.mode = Mode::Interpolate;
        let cell = CellPos {
            ix: (lx / cw) as usize,
            iy: 0,
            iz: (lz / cw) as usize,
            fx: f64::from(lx % cw) / f64::from(cw),
            fy: 0.0,
            fz: f64::from(lz % cw) / f64::from(cw),
            corners_x,
            corners_y,
            corners_z,
        };
        let col = ColumnPos {
            x: cx * 16 + lx,
            z: cz * 16 + lz,
            min_y: self.min_y,
            cell_height: ch,
            cell,
        };
        self.program.eval_batch(self.final_density, e, &col, out);
    }

    /// Fills `out` (`column_len` bytes, index `((y - min_y) * 16 + z) * 16 + x`) with
    /// [`AIR`], [`SOLID`], [`FLUID`] or [`LAVA`] for chunk (cx, cz).
    pub fn generate(&self, cx: i32, cz: i32, e: &mut Eval, out: &mut [u8]) {
        self.prepare_chunk(cx, cz, e);
        let mut density = std::mem::take(&mut e.column_buffer);
        density.clear();
        density.resize(self.height as usize, 0.0);
        for lz in 0..16 {
            for lx in 0..16 {
                self.column_density(cx, cz, lx, lz, e, &mut density);
                for (ly, d) in density.iter().enumerate() {
                    let y = self.min_y + ly as i32;
                    let block = if *d > 0.0 {
                        SOLID
                    } else if y < self.sea_level {
                        match self.lava_at_or_below {
                            Some(l) if y <= l => LAVA,
                            _ => FLUID,
                        }
                    } else {
                        AIR
                    };
                    out[(ly * 16 + lz as usize) * 16 + lx as usize] = block;
                }
            }
        }
        e.column_buffer = density;
    }

    /// Generates `chunks` on all cores. `sink` gets the chunk's index in `chunks` and its blocks.
    pub fn generate_many(&self, chunks: &[(i32, i32)], sink: impl Fn(usize, &[u8]) + Sync) {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(chunks.len().max(1));
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    let mut e = self.new_eval();
                    let mut out = vec![0u8; self.column_len()];
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(cx, cz)) = chunks.get(i) else {
                            break;
                        };
                        self.generate(cx, cz, &mut e, &mut out);
                        sink(i, &out);
                    }
                });
            }
        });
    }
}
