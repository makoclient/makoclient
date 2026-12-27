//! Pairs the quads of both renderers and names what differs.

use std::collections::{HashMap, HashSet};

use mako_world::blocks::render_tables;
use mako_world::{BlockState, World};

use crate::quad::{Layer, Quad, Vertex};
use crate::recording::SectionRecord;
use crate::report::{Kind, Report, describe};

/// Half the smallest step of our packed model vertices (1/128 block).
const POS_TOLERANCE: f32 = 0.0040;
/// Half the step of our liquid texture coordinates and vanilla's 0.01 texel pull against bleeding.
/// Gaps below this keep a quad in front of the block behind it (liquids have theirs in the shader).
const HAIR: f32 = 0.0009;
const GAP_TOLERANCE: f32 = 0.0001;
const UV_TOLERANCE: f32 = 0.045;
/// Vanilla rounds down to a byte after each of its up to three multiplications.
/// The real client rounds down twice where we keep the exact product.
const COLOR_TOLERANCE: f32 = 1.5;
/// Vanilla rounds light down, so a position off by a float's last digit costs 1 of 240.
const LIGHT_TOLERANCE: f32 = 1.0;
const PAIR_DISTANCE: f32 = 0.6;

struct Pair {
    real: usize,
    ours: usize,
    distance: f32,
    turn: usize,
    cost: f32,
}

fn distance(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

fn worst(real: &Quad, ours: &Quad, turn: usize, by: impl Fn(&Vertex, &Vertex) -> f32) -> f32 {
    (0..4)
        .map(|i| by(&real.vertices[i], &ours.vertices[(i + turn) % 4]))
        .fold(0.0, f32::max)
}

/// The rotation of our corners that lies closest to the real quad with its cost (position first,
/// then sprite, texture coordinates and colour). `None` for quads that face elsewhere or lie too
/// far away.
fn pair(real: &[Quad], ours: &[Quad], r: usize, o: usize) -> Option<Pair> {
    let (a, b) = (&real[r], &ours[o]);
    let facing: f32 = a.normal().iter().zip(b.normal()).map(|(x, y)| x * y).sum();
    if facing < 0.5 {
        return None;
    }
    let (distance, turn) = (0..4)
        .map(|turn| (worst(a, b, turn, |x, y| distance(&x.pos, &y.pos)), turn))
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .filter(|(distance, _)| *distance < PAIR_DISTANCE)?;
    let uv = worst(a, b, turn, |x, y| self::distance(&x.uv, &y.uv));
    let color = worst(a, b, turn, |x, y| self::distance(&x.color, &y.color));
    let sprite = if a.sprite == b.sprite { 0.0 } else { 0.25 };
    Some(Pair {
        real: r,
        ours: o,
        distance,
        turn,
        cost: distance + sprite + uv / 160.0 + color / 25_500.0,
    })
}

/// How far off a corner is on the axes where the real one keeps a hair's distance from a block boundary.
fn gap_error(real: &Vertex, ours: &Vertex) -> f32 {
    let axes = real.pos.iter().zip(ours.pos);
    axes.filter(|(real, _)| (GAP_TOLERANCE..HAIR).contains(&(*real - real.round()).abs()))
        .map(|(real, ours)| (real - ours).abs())
        .fold(0.0, f32::max)
}

/// Which diagonal splits a quad only shows when its corner values do not lie on a plane.
fn bends(quad: &Quad) -> bool {
    let v = &quad.vertices;
    let bend = |f: &dyn Fn(&Vertex) -> f32| (f(&v[0]) + f(&v[2]) - f(&v[1]) - f(&v[3])).abs();
    bend(&|v| v.color[1]) > COLOR_TOLERANCE * 2.0
        || bend(&|v| v.sky) > 1.0
        || bend(&|v| v.block) > 1.0
}

/// Solid and mipped cutout look the same for textures without clear texels.
fn same_layer(real: Layer, ours: Layer, see_through: bool) -> bool {
    let special = |layer| matches!(layer, Layer::Translucent | Layer::Cutout);
    real == ours || (!special(real) && !special(ours) && !see_through)
}

fn differences(real: &Quad, ours: &Quad, pair: &Pair, clear: &HashSet<String>) -> Vec<(Kind, f32)> {
    let by = |f: fn(&Vertex, &Vertex) -> f32| worst(real, ours, pair.turn, f);
    let flag = |wrong: bool| f32::from(u8::from(wrong));
    let layer = same_layer(real.layer, ours.layer, clear.contains(&real.sprite));
    let light = by(|a, b| (a.sky - b.sky).abs().max((a.block - b.block).abs()));
    [
        (Kind::Position, pair.distance, POS_TOLERANCE),
        (Kind::Position, by(gap_error), GAP_TOLERANCE),
        (Kind::Texture, flag(real.sprite != ours.sprite), 0.0),
        (
            Kind::TextureCoordinate,
            by(|a, b| distance(&a.uv, &b.uv)),
            UV_TOLERANCE,
        ),
        (
            Kind::Color,
            by(|a, b| distance(&a.color, &b.color)),
            COLOR_TOLERANCE,
        ),
        (Kind::Light, light, LIGHT_TOLERANCE),
        (Kind::Layer, flag(!layer), 0.0),
        (Kind::Diagonal, flag(pair.turn % 2 == 1 && bends(real)), 0.0),
    ]
    .into_iter()
    .filter(|(_, error, limit)| error > limit)
    .map(|(kind, error, _)| (kind, error))
    .collect()
}

/// Our quads by the cell their centre lies in; a slope can put that one cell off.
fn cells(ours: &[Quad]) -> HashMap<[i32; 3], Vec<usize>> {
    let mut cells: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
    for (i, quad) in ours.iter().enumerate() {
        cells.entry(quad.cell()).or_default().push(i);
    }
    cells
}

fn candidates(record: &SectionRecord, real: &[Quad], cell_of: &[u16], ours: &[Quad]) -> Vec<Pair> {
    debug_assert_eq!(real.len(), cell_of.len(), "{}", record.scene);
    let cells = cells(ours);
    let mut pairs = Vec::new();
    for (r, cell) in cell_of.iter().enumerate() {
        let [x, y, z] = local(*cell);
        for step in 0..27 {
            let at = [x + step % 3 - 1, y + step / 9 - 1, z + step / 3 % 3 - 1];
            for &o in cells.get(&at).into_iter().flatten() {
                pairs.extend(pair(real, ours, r, o));
            }
        }
    }
    pairs.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    pairs
}

fn local(cell: u16) -> [i32; 3] {
    [cell & 15, cell >> 8, cell >> 4 & 15].map(i32::from)
}

/// Whether the quad lies on the boundary of its block, so that a cube there covers it for good.
fn buried(quad: &Quad, cell: [i32; 3]) -> bool {
    let normal = quad.normal();
    (0..3).any(|axis| {
        let edge = (cell[axis] + i32::from(normal[axis] > 0.0)) as f32;
        let flush = |v: &Vertex| (v.pos[axis] - edge).abs() < POS_TOLERANCE;
        normal[axis].abs() > 0.99 && quad.vertices.iter().all(flush)
    })
}

fn hides(state: BlockState, fancy: bool) -> bool {
    render_tables().state(state).occludes || (!fancy && matches!(state.id(), 18 | 161))
}

/// Prints everything about the block at `MAKO_MESH_CELL` ("x y z") to find the cause of a difference.
fn dump_cell(
    record: &SectionRecord,
    corner: [i32; 3],
    real: &[Quad],
    cell_of: &[u16],
    ours: &[Quad],
    world: &World,
) {
    let Ok(wanted) = std::env::var("MAKO_MESH_CELL") else {
        return;
    };
    let at: Vec<i32> = wanted.split(' ').filter_map(|v| v.parse().ok()).collect();
    let [x, y, z] = at[..] else { return };
    let cell = [x - corner[0], y - corner[1], z - corner[2]];
    if cell.iter().any(|v| !(0..16).contains(v)) {
        return;
    }
    let mut out = format!("== {} {}\n", record.scene, record.settings);
    for step in 0..27 {
        let [dx, dy, dz] = [step % 3 - 1, step / 9 - 1, step / 3 % 3 - 1];
        let state = world.block(x + dx, y + dy, z + dz);
        if !state.is_air() {
            out += &format!("{dx} {dy} {dz}: {}:{}  ", state.id(), state.meta());
        }
    }
    for (quad, _) in real.iter().zip(cell_of).filter(|(_, c)| local(**c) == cell) {
        out += &format!("\n  real {}", describe(quad));
    }
    for quad in ours.iter().filter(|q| q.cell() == cell) {
        out += &format!("\n  ours {}", describe(quad));
    }
    println!("{out}");
}

pub fn compare(
    record: &SectionRecord,
    world: &World,
    ours: &[Quad],
    clear: &HashSet<String>,
) -> Report {
    let mut report = Report::default();
    let corner = [record.pos.x, record.pos.y, record.pos.z].map(|v| v * 16);
    let locate = |cell: [i32; 3]| -> (BlockState, String) {
        let [x, y, z]: [i32; 3] = std::array::from_fn(|i| corner[i] + cell[i]);
        let place = format!("{} [{x}, {y}, {z}] {}", record.scene, record.settings);
        (world.block(x, y, z), place)
    };
    let cell_of: Vec<u16> = record
        .blocks
        .iter()
        .flat_map(|b| std::iter::repeat_n(b.cell, b.quads.len()))
        .collect();
    let real: Vec<Quad> = record
        .blocks
        .iter()
        .flat_map(|b| b.quads.iter().cloned())
        .collect();
    dump_cell(record, corner, &real, &cell_of, ours, world);
    let mut real_used = vec![false; real.len()];
    let mut ours_used = vec![false; ours.len()];
    let mut wrong = 0;
    for pair in candidates(record, &real, &cell_of, ours) {
        if real_used[pair.real] || ours_used[pair.ours] {
            continue;
        }
        real_used[pair.real] = true;
        ours_used[pair.ours] = true;
        let (a, b) = (&real[pair.real], &ours[pair.ours]);
        let found = differences(a, b, &pair, clear);
        if found.is_empty() {
            continue;
        }
        wrong += 1;
        let (state, place) = locate(local(cell_of[pair.real]));
        for (kind, error) in found {
            report.add(kind, state, error, || {
                format!(
                    "{place}\n    real {}\n    ours {}",
                    describe(a),
                    describe(b)
                )
            });
        }
    }
    let faced = |cell: [i32; 3], quad: &Quad| {
        let normal = quad.normal();
        let (state, _) = locate(std::array::from_fn(|i| cell[i] + normal[i].round() as i32));
        state
    };
    for r in (0..real.len()).filter(|&r| !real_used[r]) {
        let cell = local(cell_of[r]);
        if buried(&real[r], cell) && hides(faced(cell, &real[r]), record.settings.fancy) {
            continue;
        }
        wrong += 1;
        let (state, place) = locate(cell);
        report.add(Kind::Missing, state, 0.0, || {
            format!("{place}\n    real {}", describe(&real[r]))
        });
        report.add_faced(Kind::Missing, state, faced(cell, &real[r]));
    }
    for o in (0..ours.len()).filter(|&o| !ours_used[o]) {
        wrong += 1;
        let cell = ours[o].cell();
        let (state, place) = locate(cell);
        report.add(Kind::Extra, state, 0.0, || {
            format!("{place}\n    ours {}", describe(&ours[o]))
        });
        report.add_faced(Kind::Extra, state, faced(cell, &ours[o]));
    }
    let name = format!("{} {}", record.scene, record.settings);
    report.add_scene(name, wrong, real.len());
    report
}
