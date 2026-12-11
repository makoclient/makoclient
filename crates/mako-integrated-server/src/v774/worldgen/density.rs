//! Density functions: JSON parser, compiler to a flat node list, and evaluator.
//!
//! Field names and the meaning of each type come from the Minecraft Wiki page "Density function"
//! (revision 3378123, 2026-01-10, the last one before 1.21.11's successor) and "Noise router"
//! (revision 3347200). Spline evaluation follows cubiomes `biomenoise.c` `getSpline` in float
//! math; shift sampling follows cubiomes `sampleBiomeNoise`. Rarity mappers for
//! `weird_scaled_sampler` are the thresholds listed on the wiki page. Every hypothesis that the
//! wiki does not settle (blended-noise seeding and scale, cell interpolation order) is checked by
//! the oracle stages in `tools/worldgen-oracle`.

use std::collections::HashMap;

use serde_json::Value;

use super::data::{WorldgenData, full_id};
use super::noise::{BlendedNoise, BlendedParams, JavaRandom, NormalNoise};
use super::rng::{Positional, Xoroshiro};

pub type NodeId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapper {
    Type1,
    Type2,
}

impl Mapper {
    #[inline]
    fn scale(self, v: f64) -> f64 {
        match self {
            Self::Type1 => {
                if v < -0.5 {
                    0.75
                } else if v < 0.0 {
                    1.0
                } else if v < 0.5 {
                    1.5
                } else {
                    2.0
                }
            }
            Self::Type2 => {
                if v < -0.75 {
                    0.5
                } else if v < -0.5 {
                    0.75
                } else if v < 0.5 {
                    1.0
                } else if v < 0.75 {
                    2.0
                } else {
                    3.0
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum Node {
    Const(f64),
    Add(NodeId, NodeId),
    Mul(NodeId, NodeId),
    Min(NodeId, NodeId),
    Max(NodeId, NodeId),
    Abs(NodeId),
    Square(NodeId),
    Cube(NodeId),
    HalfNegative(NodeId),
    QuarterNegative(NodeId),
    Squeeze(NodeId),
    Invert(NodeId),
    Clamp {
        input: NodeId,
        min: f64,
        max: f64,
    },
    RangeChoice {
        input: NodeId,
        min: f64,
        max: f64,
        inside: NodeId,
        outside: NodeId,
    },
    YClampedGradient {
        from_y: f64,
        to_y: f64,
        from_value: f64,
        to_value: f64,
    },
    Noise {
        noise: u32,
        xz_scale: f64,
        y_scale: f64,
    },
    ShiftedNoise {
        noise: u32,
        xz_scale: f64,
        y_scale: f64,
        shift_x: NodeId,
        shift_y: NodeId,
        shift_z: NodeId,
    },
    ShiftA(u32),
    ShiftB(u32),
    Shift(u32),
    WeirdScaled {
        input: NodeId,
        noise: u32,
        mapper: Mapper,
    },
    Spline(u32),
    Blended(u32),
    /// Cell-interpolated input; `slot` indexes the per-chunk corner arrays.
    Interpolated {
        input: NodeId,
        slot: u32,
    },
    /// One value per 4x4 column, sampled at the column's corner and Y 0.
    FlatCache {
        input: NodeId,
        slot: u32,
    },
    /// A shared (named) function or `cache_once`: evaluated once per position.
    Memo {
        input: NodeId,
        slot: u32,
    },
    FindTopSurface {
        density: NodeId,
        upper_bound: NodeId,
        lower_bound: i32,
        cell_height: i32,
    },
    /// A subtree that does not read Y, kept for the current column (exact: same value at any Y).
    ColumnCache {
        input: NodeId,
        slot: u32,
    },
    /// Not supported yet (End islands); evaluates to 0.
    Unsupported,
}

impl Node {
    fn children_mut(&mut self) -> Vec<&mut NodeId> {
        match self {
            Node::Add(a, b) | Node::Mul(a, b) | Node::Min(a, b) | Node::Max(a, b) => vec![a, b],
            Node::Abs(a)
            | Node::Square(a)
            | Node::Cube(a)
            | Node::HalfNegative(a)
            | Node::QuarterNegative(a)
            | Node::Squeeze(a)
            | Node::Invert(a) => vec![a],
            Node::Clamp { input, .. } => vec![input],
            Node::RangeChoice {
                input,
                inside,
                outside,
                ..
            } => vec![input, inside, outside],
            Node::ShiftedNoise {
                shift_x,
                shift_y,
                shift_z,
                ..
            } => vec![shift_x, shift_y, shift_z],
            Node::WeirdScaled { input, .. } => vec![input],
            Node::Memo { input, .. } => vec![input],
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum SplineValue {
    Const(f32),
    Spline(u32),
}

#[derive(Debug, Clone)]
pub struct Spline {
    coordinate: NodeId,
    locations: Vec<f32>,
    values: Vec<SplineValue>,
    derivatives: Vec<f32>,
}

/// How `old_blended_noise` gets its random. The wiki does not say; the oracle picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendedSeed {
    /// Xoroshiro from the MD5 of `minecraft:terrain` (positional, like the named noises).
    #[default]
    TerrainHash,
    /// Xoroshiro seeded directly with the world seed.
    WorldSeed,
    /// `java.util.Random` with the world seed (what legacy-random dimensions use).
    JavaWorldSeed,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub blended_seed: BlendedSeed,
}

/// A compiled set of density functions for one world seed.
pub struct Program {
    pub nodes: Vec<Node>,
    splines: Vec<Spline>,
    noises: Vec<NormalNoise>,
    blended: Vec<BlendedNoise>,
    pub interpolated: Vec<NodeId>,
    pub flat_slots: u32,
    pub memo_slots: u32,
    pub column_slots: u32,
}

struct Compiler<'a> {
    data: &'a WorldgenData,
    seed: i64,
    positional: Positional,
    options: Options,
    program: Program,
    named: HashMap<String, NodeId>,
    noise_ids: HashMap<String, u32>,
}

fn num(v: &Value, key: &str) -> Result<f64, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("missing number {key}"))
}

impl Compiler<'_> {
    fn push(&mut self, node: Node) -> NodeId {
        self.program.nodes.push(node);
        (self.program.nodes.len() - 1) as NodeId
    }

    fn noise(&mut self, id: &str) -> Result<u32, String> {
        let id = full_id(id);
        if let Some(&n) = self.noise_ids.get(&id) {
            return Ok(n);
        }
        let json = self
            .data
            .noises
            .get(&id)
            .ok_or_else(|| format!("unknown noise {id}"))?;
        let first = json
            .get("firstOctave")
            .and_then(Value::as_i64)
            .ok_or_else(|| format!("{id}: no firstOctave"))? as i32;
        let amplitudes: Vec<f64> = json
            .get("amplitudes")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{id}: no amplitudes"))?
            .iter()
            .filter_map(Value::as_f64)
            .collect();
        let mut random = self.positional.from_hash_of(&id);
        self.program
            .noises
            .push(NormalNoise::new(&mut random, first, &amplitudes));
        let n = (self.program.noises.len() - 1) as u32;
        self.noise_ids.insert(id, n);
        Ok(n)
    }

    fn named(&mut self, id: &str) -> Result<NodeId, String> {
        let id = full_id(id);
        if let Some(&n) = self.named.get(&id) {
            return Ok(n);
        }
        let json = self
            .data
            .density_functions
            .get(&id)
            .ok_or_else(|| format!("unknown density function {id}"))?
            .clone();
        let inner = self.compile(&json)?;
        let node = if matches!(self.program.nodes[inner as usize], Node::Const(_)) {
            inner
        } else {
            let slot = self.program.memo_slots;
            self.program.memo_slots += 1;
            self.push(Node::Memo { input: inner, slot })
        };
        self.named.insert(id, node);
        Ok(node)
    }

    fn arg(&mut self, v: &Value, key: &str) -> Result<NodeId, String> {
        let a = v.get(key).ok_or_else(|| format!("missing {key}"))?;
        self.compile(a)
    }

    fn compile(&mut self, v: &Value) -> Result<NodeId, String> {
        if let Some(c) = v.as_f64() {
            return Ok(self.push(Node::Const(c)));
        }
        if let Some(id) = v.as_str() {
            return self.named(id);
        }
        let kind = v
            .get("type")
            .and_then(Value::as_str)
            .ok_or("density function without type")?;
        let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
        let node = match kind {
            "constant" => Node::Const(num(v, "argument")?),
            "add" | "mul" | "min" | "max" => {
                let a = self.arg(v, "argument1")?;
                let b = self.arg(v, "argument2")?;
                match kind {
                    "add" => Node::Add(a, b),
                    "mul" => Node::Mul(a, b),
                    "min" => Node::Min(a, b),
                    _ => Node::Max(a, b),
                }
            }
            "abs" | "square" | "cube" | "half_negative" | "quarter_negative" | "squeeze"
            | "invert" => {
                let a = self.arg(v, "argument")?;
                match kind {
                    "abs" => Node::Abs(a),
                    "square" => Node::Square(a),
                    "cube" => Node::Cube(a),
                    "half_negative" => Node::HalfNegative(a),
                    "quarter_negative" => Node::QuarterNegative(a),
                    "squeeze" => Node::Squeeze(a),
                    _ => Node::Invert(a),
                }
            }
            "clamp" => Node::Clamp {
                input: self.arg(v, "input")?,
                min: num(v, "min")?,
                max: num(v, "max")?,
            },
            "range_choice" => Node::RangeChoice {
                input: self.arg(v, "input")?,
                min: num(v, "min_inclusive")?,
                max: num(v, "max_exclusive")?,
                inside: self.arg(v, "when_in_range")?,
                outside: self.arg(v, "when_out_of_range")?,
            },
            "y_clamped_gradient" => Node::YClampedGradient {
                from_y: num(v, "from_y")?,
                to_y: num(v, "to_y")?,
                from_value: num(v, "from_value")?,
                to_value: num(v, "to_value")?,
            },
            "noise" => Node::Noise {
                noise: self.noise(v.get("noise").and_then(Value::as_str).ok_or("noise id")?)?,
                xz_scale: num(v, "xz_scale")?,
                y_scale: num(v, "y_scale")?,
            },
            "shifted_noise" => Node::ShiftedNoise {
                noise: self.noise(v.get("noise").and_then(Value::as_str).ok_or("noise id")?)?,
                xz_scale: num(v, "xz_scale")?,
                y_scale: num(v, "y_scale")?,
                shift_x: self.arg(v, "shift_x")?,
                shift_y: self.arg(v, "shift_y")?,
                shift_z: self.arg(v, "shift_z")?,
            },
            "shift_a" | "shift_b" | "shift" => {
                let n = self.noise(
                    v.get("argument")
                        .and_then(Value::as_str)
                        .ok_or("shift noise id")?,
                )?;
                match kind {
                    "shift_a" => Node::ShiftA(n),
                    "shift_b" => Node::ShiftB(n),
                    _ => Node::Shift(n),
                }
            }
            "weird_scaled_sampler" => Node::WeirdScaled {
                input: self.arg(v, "input")?,
                noise: self.noise(v.get("noise").and_then(Value::as_str).ok_or("noise id")?)?,
                mapper: match v.get("rarity_value_mapper").and_then(Value::as_str) {
                    Some("type_1") => Mapper::Type1,
                    Some("type_2") => Mapper::Type2,
                    other => return Err(format!("unknown rarity mapper {other:?}")),
                },
            },
            "spline" => {
                let s = self.spline(v.get("spline").ok_or("spline without spline")?)?;
                match s {
                    SplineValue::Const(c) => Node::Const(f64::from(c)),
                    SplineValue::Spline(i) => Node::Spline(i),
                }
            }
            "old_blended_noise" => {
                let params = BlendedParams {
                    xz_scale: num(v, "xz_scale")?,
                    y_scale: num(v, "y_scale")?,
                    xz_factor: num(v, "xz_factor")?,
                    y_factor: num(v, "y_factor")?,
                    smear_scale_multiplier: num(v, "smear_scale_multiplier")?,
                };
                let noise = match self.options.blended_seed {
                    BlendedSeed::TerrainHash => {
                        let mut r = self.positional.from_hash_of("minecraft:terrain");
                        BlendedNoise::new(&mut r, params)
                    }
                    BlendedSeed::WorldSeed => {
                        let mut r = Xoroshiro::from_seed(self.seed as u64);
                        BlendedNoise::new(&mut r, params)
                    }
                    BlendedSeed::JavaWorldSeed => {
                        let mut r = JavaRandom::new(self.seed);
                        BlendedNoise::new(&mut r, params)
                    }
                };
                self.program.blended.push(noise);
                Node::Blended((self.program.blended.len() - 1) as u32)
            }
            "interpolated" => {
                let input = self.arg(v, "argument")?;
                let slot = self.program.interpolated.len() as u32;
                let id = self.push(Node::Interpolated { input, slot });
                self.program.interpolated.push(id);
                return Ok(id);
            }
            "flat_cache" => {
                let input = self.arg(v, "argument")?;
                let slot = self.program.flat_slots;
                self.program.flat_slots += 1;
                Node::FlatCache { input, slot }
            }
            "cache_once" | "cache_2d" | "cache_all_in_cell" => {
                let input = self.arg(v, "argument")?;
                if kind == "cache_once" {
                    let slot = self.program.memo_slots;
                    self.program.memo_slots += 1;
                    Node::Memo { input, slot }
                } else {
                    return Ok(input);
                }
            }
            // New worlds have no old chunks to blend with: alpha 1, offset 0, density unchanged.
            "blend_alpha" => Node::Const(1.0),
            "blend_offset" | "beardifier" => Node::Const(0.0),
            "blend_density" => return self.arg(v, "argument"),
            "find_top_surface" => Node::FindTopSurface {
                density: self.arg(v, "density")?,
                upper_bound: self.arg(v, "upper_bound")?,
                lower_bound: num(v, "lower_bound")? as i32,
                cell_height: num(v, "cell_height")? as i32,
            },
            "end_islands" => Node::Unsupported,
            other => return Err(format!("unknown density function type {other}")),
        };
        Ok(self.push(node))
    }

    fn spline(&mut self, v: &Value) -> Result<SplineValue, String> {
        if let Some(c) = v.as_f64() {
            return Ok(SplineValue::Const(c as f32));
        }
        let coordinate = self.arg(v, "coordinate")?;
        let points = v
            .get("points")
            .and_then(Value::as_array)
            .ok_or("spline without points")?;
        let mut spline = Spline {
            coordinate,
            locations: Vec::new(),
            values: Vec::new(),
            derivatives: Vec::new(),
        };
        for p in points {
            spline.locations.push(num(p, "location")? as f32);
            spline.derivatives.push(num(p, "derivative")? as f32);
            let value = self.spline(p.get("value").ok_or("spline point without value")?)?;
            spline.values.push(value);
        }
        self.program.splines.push(spline);
        Ok(SplineValue::Spline((self.program.splines.len() - 1) as u32))
    }
}

/// Where a value is asked for, and what the chunk generator has precomputed.
pub struct Eval {
    generation: u32,
    counter: u32,
    memo: Vec<(u32, f64)>,
    flat: Vec<[f64; 25]>,
    flat_valid: Vec<u32>,
    flat_generation: u32,
    flat_origin: (i32, i32),
    column: Vec<(i32, i32, u32, f64)>,
    /// Per interpolated slot: corner values, index `(cx * cells_z + cz) * cells_y + cy`.
    pub corners: Vec<Vec<f64>>,
    pub mode: Mode,
    pub cell: CellPos,
    /// Reused column buffers for [`Program::eval_batch`].
    pool: Vec<Vec<f64>>,
    /// The chunk generator's density column.
    pub column_buffer: Vec<f64>,
}

/// One block column inside a chunk whose corners are already in [`Eval::corners`].
#[derive(Debug, Clone, Copy)]
pub struct ColumnPos {
    pub x: i32,
    pub z: i32,
    pub min_y: i32,
    pub cell_height: i32,
    pub cell: CellPos,
}

impl ColumnPos {
    #[inline]
    fn cell_at(&self, i: usize) -> CellPos {
        let ch = self.cell_height as usize;
        CellPos {
            iy: i / ch,
            fy: (i % ch) as f64 / f64::from(self.cell_height),
            ..self.cell
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Plain evaluation; `interpolated` passes its input through.
    Direct,
    /// Inside a chunk: `interpolated` reads the precomputed corners.
    Interpolate,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CellPos {
    pub ix: usize,
    pub iy: usize,
    pub iz: usize,
    pub fx: f64,
    pub fy: f64,
    pub fz: f64,
    pub corners_x: usize,
    pub corners_y: usize,
    pub corners_z: usize,
}

impl Eval {
    pub fn new(program: &Program) -> Self {
        Self {
            generation: 1,
            counter: 1,
            memo: vec![(0, 0.0); program.memo_slots as usize],
            flat: vec![[0.0; 25]; program.flat_slots as usize],
            flat_valid: vec![0; program.flat_slots as usize * 25],
            flat_generation: 1,
            flat_origin: (i32::MIN, i32::MIN),
            column: vec![(0, 0, 0, 0.0); program.column_slots as usize],
            corners: vec![Vec::new(); program.interpolated.len()],
            mode: Mode::Direct,
            cell: CellPos::default(),
            pool: Vec::new(),
            column_buffer: Vec::new(),
        }
    }

    /// Call before evaluating a new position.
    #[inline]
    pub fn next_point(&mut self) {
        self.counter = self.counter.wrapping_add(1);
        if self.counter == 0 {
            self.memo.iter_mut().for_each(|m| m.0 = 0);
            self.counter = 1;
        }
        self.generation = self.counter;
    }

    fn take(&mut self, n: usize) -> Vec<f64> {
        let mut v = self.pool.pop().unwrap_or_default();
        v.clear();
        v.resize(n, 0.0);
        v
    }

    fn give(&mut self, v: Vec<f64>) {
        self.pool.push(v);
    }

    /// Starts a new chunk whose flat-cache columns begin at block (x0, z0).
    pub fn start_chunk(&mut self, x0: i32, z0: i32) {
        self.flat_generation = self.flat_generation.wrapping_add(1);
        if self.flat_generation == 0 {
            self.flat_valid.iter_mut().for_each(|v| *v = 0);
            self.column.iter_mut().for_each(|c| c.2 = 0);
            self.flat_generation = 1;
        }
        self.flat_origin = (x0 >> 2, z0 >> 2);
    }
}

#[inline]
fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

#[inline]
fn lerp_f32(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

impl Program {
    /// Compiles density function `json` (an id, a number or an object) for `seed`.
    pub fn compile(
        data: &WorldgenData,
        seed: i64,
        options: Options,
        roots: &[&Value],
    ) -> Result<(Self, Vec<NodeId>), String> {
        let mut c = Compiler {
            data,
            seed,
            positional: Positional::from_world_seed(seed),
            options,
            program: Program {
                nodes: Vec::new(),
                splines: Vec::new(),
                noises: Vec::new(),
                blended: Vec::new(),
                interpolated: Vec::new(),
                flat_slots: 0,
                memo_slots: 0,
                column_slots: 0,
            },
            named: HashMap::new(),
            noise_ids: HashMap::new(),
        };
        let mut ids = Vec::new();
        for root in roots {
            ids.push(c.compile(root)?);
        }
        let mut program = c.program;
        program.add_column_caches();
        Ok((program, ids))
    }

    /// Whether each node's value can change with Y (nodes are stored children first).
    fn depends_on_y(&self) -> Vec<bool> {
        let mut dep = vec![false; self.nodes.len()];
        for i in 0..self.nodes.len() {
            dep[i] = match &self.nodes[i] {
                Node::Const(_) | Node::FlatCache { .. } | Node::Unsupported => false,
                Node::ShiftA(_) | Node::ShiftB(_) => false,
                Node::Noise { y_scale, .. } => *y_scale != 0.0,
                Node::ShiftedNoise {
                    y_scale,
                    shift_x,
                    shift_y,
                    shift_z,
                    ..
                } => {
                    *y_scale != 0.0
                        || dep[*shift_x as usize]
                        || dep[*shift_y as usize]
                        || dep[*shift_z as usize]
                }
                Node::Spline(s) => self.spline_depends_on_y(*s, &dep),
                Node::YClampedGradient { .. }
                | Node::Shift(_)
                | Node::WeirdScaled { .. }
                | Node::Blended(_)
                | Node::Interpolated { .. }
                | Node::FindTopSurface { .. } => true,
                other => {
                    let mut n = other.clone();
                    n.children_mut().iter().any(|c| dep[**c as usize])
                }
            };
        }
        dep
    }

    fn spline_depends_on_y(&self, s: u32, dep: &[bool]) -> bool {
        let sp = &self.splines[s as usize];
        dep[sp.coordinate as usize]
            || sp.values.iter().any(|v| match v {
                SplineValue::Const(_) => false,
                SplineValue::Spline(i) => self.spline_depends_on_y(*i, dep),
            })
    }

    /// Puts a per-column cache above every Y-free subtree that a Y-dependent node reads.
    fn add_column_caches(&mut self) {
        let dep = self.depends_on_y();
        let mut cache_of: HashMap<NodeId, NodeId> = HashMap::new();
        for i in 0..dep.len() {
            if !dep[i] {
                continue;
            }
            let mut node = self.nodes[i].clone();
            let mut changed = false;
            for child in node.children_mut() {
                let c = *child;
                if dep[c as usize]
                    || matches!(
                        self.nodes[c as usize],
                        Node::Const(_) | Node::FlatCache { .. } | Node::ColumnCache { .. }
                    )
                {
                    continue;
                }
                let cached = *cache_of.entry(c).or_insert_with(|| {
                    let slot = self.column_slots;
                    self.column_slots += 1;
                    self.nodes.push(Node::ColumnCache { input: c, slot });
                    (self.nodes.len() - 1) as NodeId
                });
                *child = cached;
                changed = true;
            }
            if changed {
                self.nodes[i] = node;
            }
        }
    }

    pub fn noise_count(&self) -> usize {
        self.noises.len()
    }

    /// Evaluates node `id` at block position (x, y, z).
    pub fn eval(&self, id: NodeId, e: &mut Eval, x: i32, y: i32, z: i32) -> f64 {
        match &self.nodes[id as usize] {
            Node::Const(c) => *c,
            Node::Add(a, b) => self.eval(*a, e, x, y, z) + self.eval(*b, e, x, y, z),
            Node::Mul(a, b) => self.eval(*a, e, x, y, z) * self.eval(*b, e, x, y, z),
            Node::Min(a, b) => self.eval(*a, e, x, y, z).min(self.eval(*b, e, x, y, z)),
            Node::Max(a, b) => self.eval(*a, e, x, y, z).max(self.eval(*b, e, x, y, z)),
            Node::Abs(a) => self.eval(*a, e, x, y, z).abs(),
            Node::Square(a) => {
                let v = self.eval(*a, e, x, y, z);
                v * v
            }
            Node::Cube(a) => {
                let v = self.eval(*a, e, x, y, z);
                v * v * v
            }
            Node::HalfNegative(a) => {
                let v = self.eval(*a, e, x, y, z);
                if v > 0.0 { v } else { v * 0.5 }
            }
            Node::QuarterNegative(a) => {
                let v = self.eval(*a, e, x, y, z);
                if v > 0.0 { v } else { v * 0.25 }
            }
            Node::Squeeze(a) => {
                let v = self.eval(*a, e, x, y, z).clamp(-1.0, 1.0);
                v / 2.0 - v * v * v / 24.0
            }
            Node::Invert(a) => 1.0 / self.eval(*a, e, x, y, z),
            Node::Clamp { input, min, max } => self.eval(*input, e, x, y, z).clamp(*min, *max),
            Node::RangeChoice {
                input,
                min,
                max,
                inside,
                outside,
            } => {
                let v = self.eval(*input, e, x, y, z);
                if v >= *min && v < *max {
                    self.eval(*inside, e, x, y, z)
                } else {
                    self.eval(*outside, e, x, y, z)
                }
            }
            Node::YClampedGradient {
                from_y,
                to_y,
                from_value,
                to_value,
            } => {
                let t = (f64::from(y) - from_y) / (to_y - from_y);
                if t <= 0.0 {
                    *from_value
                } else if t >= 1.0 {
                    *to_value
                } else {
                    lerp(t, *from_value, *to_value)
                }
            }
            Node::Noise {
                noise,
                xz_scale,
                y_scale,
            } => self.noises[*noise as usize].sample(
                f64::from(x) * xz_scale,
                f64::from(y) * y_scale,
                f64::from(z) * xz_scale,
            ),
            Node::ShiftedNoise {
                noise,
                xz_scale,
                y_scale,
                shift_x,
                shift_y,
                shift_z,
            } => {
                let sx = self.eval(*shift_x, e, x, y, z);
                let sy = self.eval(*shift_y, e, x, y, z);
                let sz = self.eval(*shift_z, e, x, y, z);
                self.noises[*noise as usize].sample(
                    f64::from(x) * xz_scale + sx,
                    f64::from(y) * y_scale + sy,
                    f64::from(z) * xz_scale + sz,
                )
            }
            Node::ShiftA(n) => {
                self.noises[*n as usize].sample(f64::from(x) * 0.25, 0.0, f64::from(z) * 0.25) * 4.0
            }
            Node::ShiftB(n) => {
                self.noises[*n as usize].sample(f64::from(z) * 0.25, f64::from(x) * 0.25, 0.0) * 4.0
            }
            Node::Shift(n) => {
                self.noises[*n as usize].sample(
                    f64::from(x) * 0.25,
                    f64::from(y) * 0.25,
                    f64::from(z) * 0.25,
                ) * 4.0
            }
            Node::WeirdScaled {
                input,
                noise,
                mapper,
            } => {
                let scale = mapper.scale(self.eval(*input, e, x, y, z));
                scale
                    * self.noises[*noise as usize]
                        .sample(
                            f64::from(x) / scale,
                            f64::from(y) / scale,
                            f64::from(z) / scale,
                        )
                        .abs()
            }
            Node::Spline(s) => f64::from(self.spline(*s, e, x, y, z)),
            Node::Blended(b) => {
                self.blended[*b as usize].sample(f64::from(x), f64::from(y), f64::from(z))
            }
            Node::Interpolated { input, slot } => {
                if e.mode == Mode::Direct {
                    return self.eval(*input, e, x, y, z);
                }
                let c = e.cell;
                let v = &e.corners[*slot as usize];
                let sy = c.corners_y;
                let sz = c.corners_z;
                let at = |ix: usize, iy: usize, iz: usize| v[(ix * sz + iz) * sy + iy];
                // y first, then x, then z (cubiomes `getSurfaceHeight`, "not x, y, z").
                let x0z0 = lerp(c.fy, at(c.ix, c.iy, c.iz), at(c.ix, c.iy + 1, c.iz));
                let x1z0 = lerp(c.fy, at(c.ix + 1, c.iy, c.iz), at(c.ix + 1, c.iy + 1, c.iz));
                let x0z1 = lerp(c.fy, at(c.ix, c.iy, c.iz + 1), at(c.ix, c.iy + 1, c.iz + 1));
                let x1z1 = lerp(
                    c.fy,
                    at(c.ix + 1, c.iy, c.iz + 1),
                    at(c.ix + 1, c.iy + 1, c.iz + 1),
                );
                let z0 = lerp(c.fx, x0z0, x1z0);
                let z1 = lerp(c.fx, x0z1, x1z1);
                lerp(c.fz, z0, z1)
            }
            Node::FlatCache { input, slot } => {
                let qx = x >> 2;
                let qz = z >> 2;
                let (ox, oz) = e.flat_origin;
                let (dx, dz) = (qx - ox, qz - oz);
                if (0..5).contains(&dx) && (0..5).contains(&dz) {
                    let i = (dx * 5 + dz) as usize;
                    let valid = *slot as usize * 25 + i;
                    if e.flat_valid[valid] == e.flat_generation {
                        return e.flat[*slot as usize][i];
                    }
                    let v = self.eval_column(*input, e, qx << 2, qz << 2);
                    e.flat[*slot as usize][i] = v;
                    e.flat_valid[valid] = e.flat_generation;
                    v
                } else {
                    self.eval_column(*input, e, qx << 2, qz << 2)
                }
            }
            Node::Memo { input, slot } => {
                let m = e.memo[*slot as usize];
                if m.0 == e.generation {
                    return m.1;
                }
                let v = self.eval(*input, e, x, y, z);
                e.memo[*slot as usize] = (e.generation, v);
                v
            }
            Node::FindTopSurface {
                density,
                upper_bound,
                lower_bound,
                cell_height,
            } => {
                let top = self.eval(*upper_bound, e, x, y, z).floor() as i32;
                let step = (*cell_height).max(1);
                let mut yy = top.div_euclid(step) * step;
                let saved = e.generation;
                let mut found = f64::from(*lower_bound);
                while yy >= *lower_bound {
                    e.next_point();
                    if self.eval(*density, e, x, yy, z) > 0.0 {
                        found = f64::from(yy);
                        break;
                    }
                    yy -= step;
                }
                e.generation = saved;
                found
            }
            Node::ColumnCache { input, slot } => {
                let c = e.column[*slot as usize];
                if c.0 == x && c.1 == z && c.2 == e.flat_generation {
                    return c.3;
                }
                let v = self.eval(*input, e, x, y, z);
                e.column[*slot as usize] = (x, z, e.flat_generation, v);
                v
            }
            Node::Unsupported => 0.0,
        }
    }

    /// Evaluates a 2-D input at a column corner, Y 0, with its own memo generation.
    fn eval_column(&self, input: NodeId, e: &mut Eval, x: i32, z: i32) -> f64 {
        let saved = e.generation;
        e.next_point();
        let mode = e.mode;
        e.mode = Mode::Direct;
        let v = self.eval(input, e, x, 0, z);
        e.mode = mode;
        e.generation = saved;
        v
    }

    /// Evaluates node `id` for every block of a column at once (`out.len()` blocks from
    /// `min_y`). Same arithmetic per block as [`Program::eval`] in interpolate mode; branches of
    /// `range_choice` are both computed and selected per block, which gives the same values
    /// because every density function is pure.
    pub fn eval_batch(&self, id: NodeId, e: &mut Eval, col: &ColumnPos, out: &mut [f64]) {
        let n = out.len();
        macro_rules! binary {
            ($a:expr, $b:expr, $op:expr) => {{
                self.eval_batch($a, e, col, out);
                let mut t = e.take(n);
                self.eval_batch($b, e, col, &mut t);
                for (o, v) in out.iter_mut().zip(&t) {
                    *o = $op(*o, *v);
                }
                e.give(t);
            }};
        }
        macro_rules! unary {
            ($a:expr, $op:expr) => {{
                self.eval_batch($a, e, col, out);
                for o in out.iter_mut() {
                    *o = $op(*o);
                }
            }};
        }
        match &self.nodes[id as usize] {
            Node::Const(c) => out.fill(*c),
            Node::Add(a, b) => binary!(*a, *b, |x: f64, y: f64| x + y),
            Node::Mul(a, b) => binary!(*a, *b, |x: f64, y: f64| x * y),
            Node::Min(a, b) => binary!(*a, *b, |x: f64, y: f64| x.min(y)),
            Node::Max(a, b) => binary!(*a, *b, |x: f64, y: f64| x.max(y)),
            Node::Abs(a) => unary!(*a, |v: f64| v.abs()),
            Node::Square(a) => unary!(*a, |v: f64| v * v),
            Node::Cube(a) => unary!(*a, |v: f64| v * v * v),
            Node::HalfNegative(a) => unary!(*a, |v: f64| if v > 0.0 { v } else { v * 0.5 }),
            Node::QuarterNegative(a) => {
                unary!(*a, |v: f64| if v > 0.0 { v } else { v * 0.25 })
            }
            Node::Squeeze(a) => unary!(*a, |v: f64| {
                let v = v.clamp(-1.0, 1.0);
                v / 2.0 - v * v * v / 24.0
            }),
            Node::Invert(a) => unary!(*a, |v: f64| 1.0 / v),
            Node::Clamp { input, min, max } => {
                let (lo, hi) = (*min, *max);
                unary!(*input, |v: f64| v.clamp(lo, hi))
            }
            Node::RangeChoice {
                input,
                min,
                max,
                inside,
                outside,
            } => {
                let mut sel = e.take(n);
                self.eval_batch(*input, e, col, &mut sel);
                let any_in = sel.iter().any(|v| *v >= *min && *v < *max);
                let any_out = sel.iter().any(|v| !(*v >= *min && *v < *max));
                if any_in && !any_out {
                    self.eval_batch(*inside, e, col, out);
                } else if any_out && !any_in {
                    self.eval_batch(*outside, e, col, out);
                } else {
                    self.eval_batch(*inside, e, col, out);
                    let mut t = e.take(n);
                    self.eval_batch(*outside, e, col, &mut t);
                    for ((o, s), v) in out.iter_mut().zip(&sel).zip(&t) {
                        if !(*s >= *min && *s < *max) {
                            *o = *v;
                        }
                    }
                    e.give(t);
                }
                e.give(sel);
            }
            Node::Memo { input, .. } => self.eval_batch(*input, e, col, out),
            Node::Interpolated { slot, .. } if e.mode == Mode::Interpolate => {
                let v = &e.corners[*slot as usize];
                let c = col.cell;
                let sy = c.corners_y;
                let sz = c.corners_z;
                let base00 = (c.ix * sz + c.iz) * sy;
                let base10 = ((c.ix + 1) * sz + c.iz) * sy;
                let base01 = (c.ix * sz + c.iz + 1) * sy;
                let base11 = ((c.ix + 1) * sz + c.iz + 1) * sy;
                let ch = col.cell_height as usize;
                for (i, o) in out.iter_mut().enumerate() {
                    let iy = i / ch;
                    let fy = (i % ch) as f64 / f64::from(col.cell_height);
                    // y first, then x, then z, as in `eval`.
                    let x0z0 = lerp(fy, v[base00 + iy], v[base00 + iy + 1]);
                    let x1z0 = lerp(fy, v[base10 + iy], v[base10 + iy + 1]);
                    let x0z1 = lerp(fy, v[base01 + iy], v[base01 + iy + 1]);
                    let x1z1 = lerp(fy, v[base11 + iy], v[base11 + iy + 1]);
                    let z0 = lerp(c.fx, x0z0, x1z0);
                    let z1 = lerp(c.fx, x0z1, x1z1);
                    *o = lerp(c.fz, z0, z1);
                }
            }
            _ => {
                // Anything else: one block at a time.
                let saved = e.cell;
                for (i, o) in out.iter_mut().enumerate() {
                    e.cell = col.cell_at(i);
                    e.next_point();
                    *o = self.eval(id, e, col.x, col.min_y + i as i32, col.z);
                }
                e.cell = saved;
            }
        }
    }

    fn spline_value(&self, v: SplineValue, e: &mut Eval, x: i32, y: i32, z: i32) -> f32 {
        match v {
            SplineValue::Const(c) => c,
            SplineValue::Spline(s) => self.spline(s, e, x, y, z),
        }
    }

    /// cubiomes `getSpline`: cubic Hermite between the two points around the input, linear
    /// extension outside the first and last point. All in f32.
    fn spline(&self, s: u32, e: &mut Eval, x: i32, y: i32, z: i32) -> f32 {
        let sp = &self.splines[s as usize];
        let f = self.eval(sp.coordinate, e, x, y, z) as f32;
        let n = sp.locations.len();
        let i = sp.locations.iter().position(|&l| l >= f).unwrap_or(n);
        if i == 0 || i == n {
            let i = if i == n { n - 1 } else { 0 };
            let v = self.spline_value(sp.values[i], e, x, y, z);
            return v + sp.derivatives[i] * (f - sp.locations[i]);
        }
        let g = sp.locations[i - 1];
        let h = sp.locations[i];
        let k = (f - g) / (h - g);
        let l = sp.derivatives[i - 1];
        let m = sp.derivatives[i];
        let n0 = self.spline_value(sp.values[i - 1], e, x, y, z);
        let o = self.spline_value(sp.values[i], e, x, y, z);
        let p = l * (h - g) - (o - n0);
        let q = -m * (h - g) + (o - n0);
        lerp_f32(k, n0, o) + k * (1.0 - k) * lerp_f32(k, p, q)
    }
}
