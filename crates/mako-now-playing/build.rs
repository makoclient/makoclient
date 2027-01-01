fn release_version() -> String {
    let config =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../mako-launcher/tauri.conf.json");
    println!("cargo:rerun-if-changed={}", config.display());
    std::fs::read_to_string(config)
        .ok()
        .and_then(|text| {
            let rest = text.split("\"version\"").nth(1)?;
            let value = rest.split('"').nth(1)?;
            Some(value.to_owned())
        })
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap_or_default())
}

fn main() {
    println!("cargo:rustc-env=MAKO_RELEASE_VERSION={}", release_version());
    println!("cargo:rerun-if-changed=build.rs");
}
