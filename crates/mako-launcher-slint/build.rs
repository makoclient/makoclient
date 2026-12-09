use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let conf = Path::new("../mako-launcher/tauri.conf.json");
    println!("cargo:rerun-if-changed={}", conf.display());
    let version = std::fs::read_to_string(conf)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value["version"].as_str().map(str::to_owned))
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    println!("cargo:rustc-env=MAKO_LAUNCHER_VERSION={version}");
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_edition((1, 19)),
    )?;
    Ok(())
}
