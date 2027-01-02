//! Files for the generator that works with the player's own game files. These numbers are ours:
//! hills of one noise, so steep that there is lava in holes at the bottom, and two biomes.

use std::io::Write;
use std::path::Path;

use mako_integrated_server::v774::VanillaFiles;
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn noise(name: &str, scale: f64) -> Value {
    json!({"type": "minecraft:noise", "noise": name, "xz_scale": scale, "y_scale": scale})
}

pub fn files(dir: &Path) -> VanillaFiles {
    let ground = json!({
        "type": "minecraft:y_clamped_gradient",
        "from_y": 0, "to_y": 100, "from_value": 1.0, "to_value": -1.0,
    });
    let hills = json!({
        "type": "minecraft:mul", "argument1": 1.8, "argument2": noise("minecraft:hills", 1.0),
    });
    let land = json!({"type": "minecraft:add", "argument1": ground, "argument2": hills});
    let settings = json!({
        "noise": {"min_y": -64, "height": 384, "size_horizontal": 1, "size_vertical": 2},
        "sea_level": 44,
        "default_block": {"Name": "minecraft:stone"},
        "default_fluid": {"Name": "minecraft:water", "Properties": {"level": "0"}},
        "noise_router": {
            "final_density": {"type": "minecraft:interpolated", "argument": land},
            "temperature": noise("minecraft:warmth", 0.5),
            "vegetation": 0, "continents": 0, "erosion": 0, "depth": 0, "ridges": 0,
        },
    });
    let biome = |name: &str, warmth: [f64; 2]| {
        json!({"biome": format!("minecraft:{name}"), "parameters": {
            "temperature": warmth, "humidity": 0, "continentalness": 0, "erosion": 0,
            "depth": 0, "weirdness": 0, "offset": 0,
        }})
    };
    let biomes = json!({"biomes": [biome("plains", [-1.0, 0.0]), biome("desert", [0.0, 1.0])]});
    let found = VanillaFiles {
        jar: dir.join("game.zip"),
        biome_parameters: dir.join("biomes.json"),
    };
    let mut zip = ZipWriter::new(std::fs::File::create(&found.jar).unwrap());
    for (name, content) in [
        ("noise_settings/overworld", settings),
        (
            "noise/hills",
            json!({"firstOctave": -5, "amplitudes": [1.0, 0.5]}),
        ),
        (
            "noise/warmth",
            json!({"firstOctave": -6, "amplitudes": [1.0]}),
        ),
    ] {
        let name = format!("data/minecraft/worldgen/{name}.json");
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content.to_string().as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    std::fs::write(&found.biome_parameters, biomes.to_string()).unwrap();
    found
}
