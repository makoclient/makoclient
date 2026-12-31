use std::fs;
use std::path::Path;

use serde_json::Value;

pub fn speed_rows(scenarios: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces")
        .join(scenarios)
        .join("speed.json");
    serde_json::from_str(&fs::read_to_string(path).expect("fixture")).expect("json")
}

pub fn velocities(row: &Value) -> Vec<[f64; 3]> {
    row["v"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| [0, 1, 2].map(|axis| v[axis].as_f64().unwrap()))
        .collect()
}

pub fn compare(
    name: &str,
    many: bool,
    real: &[[f64; 3]],
    ours: &[[f64; 3]],
    failures: &mut Vec<String>,
) {
    if ours.is_empty() {
        failures.push(format!("{name}: we make none"));
        return;
    }
    let mean =
        |v: &[[f64; 3]], axis: usize| v.iter().map(|p| p[axis]).sum::<f64>() / v.len() as f64;
    let size =
        |v: &[[f64; 3]], axis: usize| v.iter().map(|p| p[axis].abs()).sum::<f64>() / v.len() as f64;
    for axis in 0..3 {
        let (real_mean, our_mean) = (mean(real, axis), mean(ours, axis));
        let (real_size, our_size) = (size(real, axis), size(ours, axis));
        let close = if many {
            (our_size - real_size).abs() <= 0.4 * real_size + 0.04
                && (our_mean - real_mean).abs() <= 0.5 * real_size + 0.05
        } else {
            (our_mean - real_mean).abs() <= 0.2
        };
        if !close {
            failures.push(format!(
                "{name} {} axis {axis}: real {real_mean:+.3} ({real_size:.3}), ours {our_mean:+.3} ({our_size:.3})",
                if many { "spread" } else { "aimed" },
            ));
        }
    }
}
