//! How much experience a block gives, and which orbs an amount becomes, as the real 1.21.11 server
//! has it (`1.21.11-experience/blocks.json`, run 53168766877).

use super::items::Rng;

/// What an orb can be worth when it comes into the world.
pub const SIZES: [i32; 11] = [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1];

/// The orbs of an amount: always the largest that still fits.
pub fn split(mut amount: i32) -> impl Iterator<Item = i32> {
    std::iter::from_fn(move || {
        let size = SIZES.into_iter().find(|size| *size <= amount)?;
        amount -= size;
        Some(size)
    })
}

/// The points to pay now: a part of one is the chance of a whole one.
pub fn whole_points(experience: f32, rng: &mut Rng) -> i32 {
    let part = f64::from(experience.fract());
    let extra = part > 0.0 && rng.unit() < part;
    (experience.floor() as i32).saturating_add(i32::from(extra))
}

/// What a block gives the player who breaks it with a tool that fits. `natural` is the state of a
/// creaking heart.
pub fn of_block(block: &str, natural: bool, silk_touch: bool, rng: &mut Rng) -> i32 {
    let mut roll =
        |least: i32, most: i32| least + (rng.unit() * f64::from(most - least + 1)) as i32;
    match block.strip_prefix("deepslate_").unwrap_or(block) {
        "spawner" => 15 + roll(0, 14) + roll(0, 14),
        "creaking_heart" if natural => roll(20, 24),
        _ if silk_touch => 0,
        "coal_ore" => roll(0, 2),
        "nether_gold_ore" => roll(0, 1),
        "redstone_ore" => roll(1, 5),
        "lapis_ore" | "nether_quartz_ore" => roll(2, 5),
        "diamond_ore" | "emerald_ore" => roll(3, 7),
        "sculk" => 1,
        "sculk_sensor" | "calibrated_sculk_sensor" | "sculk_catalyst" | "sculk_shrieker" => 5,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn recording() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mako-difftest/traces/1.21.11-experience/blocks.json"
        );
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn an_amount_becomes_the_orbs_of_the_real_server() {
        let recording = recording();
        let splits = recording["splits"].as_array().unwrap();
        assert_eq!(splits.len(), 420);
        for row in splits {
            let amount = row[0].as_i64().unwrap() as i32;
            let ours: Value = split(amount).collect::<Vec<_>>().into();
            assert_eq!(ours, row[1], "{amount}");
        }
        assert_eq!(split(0).chain(split(-5)).count(), 0);
    }

    /// 0.35 points that were smelted paid one in 1,160 of 3,168 furnaces of the real server.
    #[test]
    fn a_part_of_a_point_is_the_chance_of_one() {
        let mut rng = Rng::new(5);
        let mut paid = |experience: f32| -> i32 {
            (0..3168).map(|_| whole_points(experience, &mut rng)).sum()
        };
        // Three times the spread of the difference of two such counts.
        assert!((paid(0.35) - 1160).abs() <= 114);
        assert!((paid(2.35) - 2 * 3168 - 1160).abs() <= 114);
        assert_eq!(paid(4.0), 4 * 3168);
        assert_eq!(paid(0.0), 0);
    }

    #[test]
    fn blocks_give_what_the_real_ones_give() {
        const DRAWS: i32 = 20_000;
        let recording = recording();
        let mut rng = Rng::new(3);
        let mut seen = 0;
        for row in recording["blocks"].as_array().unwrap() {
            let tool = row["tool"].as_str().unwrap();
            if row["how"] != "player" || !["netherite_pickaxe", "silk_touch"].contains(&tool) {
                continue;
            }
            seen += 1;
            let name = row["block"].as_str().unwrap();
            let (block, natural) = match name.split_once('[') {
                Some((block, state)) => (block, state == "natural=true]"),
                None => (name, false),
            };
            let sums: Vec<(i32, f64)> = row["sums"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(points, times)| (points.parse().unwrap(), times.as_f64().unwrap()))
                .collect();
            let samples: f64 = sums.iter().map(|(_, times)| times).sum();
            let weigh = |of: &dyn Fn(f64) -> f64| {
                let all = sums.iter().map(|(p, times)| of(f64::from(*p)) * times);
                all.sum::<f64>() / samples
            };
            let mean = weigh(&|points| points);
            let spread = weigh(&|points| (points - mean).powi(2));
            let ours: Vec<i32> = (0..DRAWS)
                .map(|_| of_block(block, natural, tool == "silk_touch", &mut rng))
                .collect();
            let range = |list: &mut dyn Iterator<Item = i32>| {
                list.fold((i32::MAX, 0), |(a, b), p| (a.min(p), b.max(p)))
            };
            assert_eq!(
                range(&mut ours.iter().copied()),
                range(&mut sums.iter().map(|(points, _)| *points)),
                "{name} with {tool}"
            );
            let found = f64::from(ours.iter().sum::<i32>()) / f64::from(DRAWS);
            let error = (spread / samples + spread / f64::from(DRAWS)).sqrt();
            assert!(
                (found - mean).abs() <= 5.0 * error,
                "{name}: {found}, not {mean}"
            );
        }
        assert_eq!(seen, 44);
    }
}
