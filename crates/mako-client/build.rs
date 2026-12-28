use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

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

fn embed_windows_icon() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let icon = "assets/icon.ico";
    println!("cargo:rerun-if-changed={icon}");
    let mut resource = tauri_winres::WindowsResource::new();
    resource
        .set_icon(icon)
        .set("FileDescription", "Mako Client")
        .set("ProductName", "Mako Client")
        .set("CompanyName", "Mako Client")
        .set("OriginalFilename", "mako-client.exe");
    resource.compile()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    embed_windows_icon()?;
    println!("cargo:rustc-env=MAKO_RELEASE_VERSION={}", release_version());
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=MAKO_GIT_COMMIT");
    let commit = std::env::var("MAKO_GIT_COMMIT")
        .ok()
        .filter(|commit| !commit.is_empty())
        .or_else(|| git(&["rev-parse", "--short=12", "HEAD"]))
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=MAKO_GIT_COMMIT={commit}");
    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={head}");
    }
    if let Some(reference) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) = git(&["rev-parse", "--git-path", &reference])
    {
        println!("cargo:rerun-if-changed={path}");
    }
    Ok(())
}
