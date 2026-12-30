use mako_physics_v774::math;
use serde_json::Value;

use super::blocks::State;
use super::level::{Heightmap, Pos};
use super::number::{field, float, int};
use super::predicate::RuleTest;
use super::{Builder, Context, Feature};

struct Config {
    size: i32,
    discard: f32,
    targets: Vec<(RuleTest, State)>,
}

impl Config {
    fn parse(value: &Value, builder: &mut Builder<'_>) -> Result<Self, String> {
        let mut targets = Vec::new();
        for target in field(value, "targets")?
            .as_array()
            .ok_or("targets is not a list")?
        {
            targets.push((
                RuleTest::parse(field(target, "target")?, builder.blocks)?,
                builder.blocks.parse(field(target, "state")?)?,
            ));
        }
        Ok(Self {
            size: int(value, "size")?.clamp(0, 64),
            discard: float(value, "discard_chance_on_air_exposure")? as f32,
            targets,
        })
    }

    fn replace(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let current = cx.level.state(at);
        for (test, state) in &self.targets {
            if test.test(cx.blocks, current) && self.keeps(cx, at) {
                return cx.set(at, *state);
            }
        }
        false
    }

    fn keeps(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        if self.discard <= 0.0 {
            return true;
        }
        if self.discard < 1.0 && cx.random.next_float() >= self.discard {
            return true;
        }
        !at.sides()
            .any(|side| cx.blocks.is_air(cx.level.state(side)))
    }
}

struct Ore(Config);

pub fn build(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String> {
    Ok(Box::new(Ore(Config::parse(value, builder)?)))
}

#[derive(Clone, Copy)]
struct Ball {
    center: [f64; 3],
    radius: f64,
}

fn along(t: f64, from: f64, to: f64) -> f64 {
    from + t * (to - from)
}

fn balls(cx: &mut Context<'_>, size: i32, at: Pos) -> Vec<Ball> {
    let angle = f64::from(cx.random.next_float() * std::f32::consts::PI);
    let reach = f64::from(size as f32 / 8.0);
    let (x, y, z) = (f64::from(at.x), f64::from(at.y), f64::from(at.z));
    let (dx, dz) = (angle.sin() * reach, angle.cos() * reach);
    let y_from = y + f64::from(cx.random.next_int(3) - 2);
    let y_to = y + f64::from(cx.random.next_int(3) - 2);
    let mut balls: Vec<Ball> = (0..size)
        .map(|i| {
            let t = i as f32 / size as f32;
            let scale = cx.random.next_double() * f64::from(size) / 16.0;
            let bulge = f64::from(math::sin(std::f32::consts::PI * t) + 1.0);
            let t = f64::from(t);
            Ball {
                center: [
                    along(t, x + dx, x - dx),
                    along(t, y_from, y_to),
                    along(t, z + dz, z - dz),
                ],
                radius: (bulge * scale + 1.0) / 2.0,
            }
        })
        .collect();
    drop_covered(&mut balls);
    balls
}

fn drop_covered(balls: &mut Vec<Ball>) {
    let mut kept = vec![true; balls.len()];
    for i in 0..balls.len() {
        for j in i + 1..balls.len() {
            if !kept[i] || !kept[j] {
                continue;
            }
            let (a, b) = (balls[i], balls[j]);
            let distance: f64 = (0..3)
                .map(|k| (a.center[k] - b.center[k]) * (a.center[k] - b.center[k]))
                .sum();
            let gap = a.radius - b.radius;
            if gap * gap > distance {
                kept[if gap > 0.0 { j } else { i }] = false;
            }
        }
    }
    let mut keep = kept.into_iter();
    balls.retain(|_| keep.next().unwrap_or(true));
}

impl Feature for Ore {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        let size = self.0.size;
        let widest = (size as f32 / 16.0 * 2.0 + 1.0) / 2.0;
        let margin = widest.ceil() as i32;
        let reach = (size as f32 / 8.0).ceil() as i32 + margin;
        let bottom = at.y - 2 - margin;
        let grounded = (at.x - reach..=at.x + reach).any(|x| {
            (at.z - reach..=at.z + reach)
                .any(|z| bottom <= cx.level.surface(Heightmap::OceanFloorWg, x, z))
        });
        if !grounded {
            return false;
        }
        let balls = balls(cx, size, at);
        let width = (reach + 2) * 2;
        let corner = at.offset(-reach - 2, -margin - 4, -reach - 2);
        let tall = margin * 2 + 8;
        let mut seen = vec![false; (width * width * tall) as usize];
        let mut placed = false;
        for ball in balls {
            let low = ball.center.map(|c| (c - ball.radius).floor() as i32);
            let high = ball.center.map(|c| (c + ball.radius).floor() as i32);
            for x in low[0]..=high[0] {
                let dx = f64::from(x) + 0.5 - ball.center[0];
                for y in low[1]..=high[1] {
                    let dy = f64::from(y) + 0.5 - ball.center[1];
                    for z in low[2]..=high[2] {
                        let dz = f64::from(z) + 0.5 - ball.center[2];
                        if dx * dx + dy * dy + dz * dz >= ball.radius * ball.radius
                            || !cx.level.contains_y(y)
                        {
                            continue;
                        }
                        let cell = ((x - corner.x) * width + (z - corner.z)) * tall + y - corner.y;
                        let Some(slot) = seen.get_mut(cell as usize) else {
                            continue;
                        };
                        if std::mem::replace(slot, true) {
                            continue;
                        }
                        placed |= self.0.replace(cx, Pos::new(x, y, z));
                    }
                }
            }
        }
        placed
    }
}

struct ScatteredOre(Config);

const SCATTER_LIMIT: i32 = 7;

pub fn build_scattered(
    value: &Value,
    builder: &mut Builder<'_>,
) -> Result<Box<dyn Feature>, String> {
    Ok(Box::new(ScatteredOre(Config::parse(value, builder)?)))
}

impl Feature for ScatteredOre {
    fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool {
        for i in 0..cx.random.next_int(self.0.size + 1) {
            let spread = i.min(SCATTER_LIMIT) as f32;
            let mut shift = || {
                let difference = cx.random.next_float() - cx.random.next_float();
                (difference * spread + 0.5).floor() as i32
            };
            let (x, y, z) = (shift(), shift(), shift());
            self.0.replace(cx, at.offset(x, y, z));
        }
        true
    }
}
