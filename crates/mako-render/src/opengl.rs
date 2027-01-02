//! What OpenGL cannot do. wgpu translates every shader to OpenGL's own language there, and that language can read a
//! texture through one sampler only, and no single texels of a depth picture. A shader that does it anyway ends the
//! client when it is built, so what needs one has to stay off.

/// Whether shaders can read single texels of a depth picture.
pub(crate) fn reads_depth_texels(backend: wgpu::Backend) -> bool {
    backend != wgpu::Backend::Gl
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use naga::back::glsl;
    use naga::proc::{BoundsCheckPolicies, BoundsCheckPolicy};
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    /// What does not translate, and why it is never built with OpenGL.
    const NOT_BUILT: [(&str, &str); 7] = [
        ("clouds.wgsl fs_behind", IMPROVED_TRANSPARENCY),
        ("clouds.wgsl fs_depth_behind", IMPROVED_TRANSPARENCY),
        ("particles.wgsl fs_behind", IMPROVED_TRANSPARENCY),
        ("weather.wgsl fs_streak_behind", IMPROVED_TRANSPARENCY),
        (
            "still.wgsl fs_main",
            "`StillTerrain::new` does not build it",
        ),
        ("hiz.wgsl from_depth", GPU_CULLING),
        ("hiz.wgsl pair_from_depth", GPU_CULLING),
    ];
    const IMPROVED_TRANSPARENCY: &str = "`Renderer::set_improved_transparency` leaves it off";
    const GPU_CULLING: &str =
        "`cull::supported` asks for `MULTI_DRAW_INDIRECT_COUNT`, which wgpu never has there";

    /// Every shader file as it is built. Without the parts of other files and the ones for shader packs.
    fn shaders(dir: &Path, prefix: &str, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            let name = format!("{prefix}{name}");
            if path.is_dir() {
                shaders(&path, &format!("{name}/"), found);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "wgsl") {
                continue;
            }
            let own = || std::fs::read_to_string(&path).unwrap();
            let source = match name.as_str() {
                "entity_records.wgsl" | "v774/entity_boxes.wgsl" => continue,
                "atlas.wgsl" | "atlas_paged.wgsl" => continue,
                "shader.wgsl" => {
                    let paged = include_str!("atlas_paged.wgsl").to_owned() + &own();
                    found.push(("shader paged".to_owned(), paged));
                    include_str!("atlas.wgsl").to_owned() + &own()
                }
                "glsl/bridge.wgsl" | "glsl/mipmaps.wgsl" => own(),
                pack if pack.starts_with("glsl/") => continue,
                "entities.wgsl" => own() + include_str!("entity_records.wgsl"),
                "v774/terrain.wgsl" => crate::v774::TERRAIN_SHADER.to_owned(),
                "v774/entities.wgsl" => crate::v774::entity_shader_source(),
                _ => own(),
            };
            found.push((name, source));
        }
    }

    /// The entry points that wgpu cannot translate, with what it says.
    fn untranslated(name: &str, source: &str, version: glsl::Version) -> Vec<(String, String)> {
        let module =
            naga::front::wgsl::parse_str(source).unwrap_or_else(|error| panic!("{name}: {error}"));
        let info = Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let options = glsl::Options {
            version,
            ..Default::default()
        };
        // As wgpu asks: OpenGL ES and versions before 4.3 lack what the check needs.
        let checked = matches!(version, glsl::Version::Desktop(430..));
        let policies = BoundsCheckPolicies {
            image_load: if checked {
                BoundsCheckPolicy::ReadZeroSkipWrite
            } else {
                BoundsCheckPolicy::Unchecked
            },
            ..Default::default()
        };
        let constants = module
            .overrides
            .iter()
            .filter_map(|(_, value)| Some((value.name.clone()?, 0.0)))
            .collect();
        let translate = |entry: &naga::EntryPoint| -> Result<(), String> {
            let place = Some((entry.stage, entry.name.as_str()));
            let (module, info) = naga::back::pipeline_constants::process_overrides(
                &module, &info, place, &constants,
            )
            .map_err(|error| error.to_string())?;
            let pipeline = glsl::PipelineOptions {
                shader_stage: entry.stage,
                entry_point: entry.name.clone(),
                multiview: None,
            };
            let mut text = String::new();
            glsl::Writer::new(&mut text, &module, &info, &options, &pipeline, policies)
                .and_then(|mut writer| writer.write())
                .map(|_| ())
                .map_err(|error| error.to_string())
        };
        let entries = module.entry_points.iter();
        entries
            .filter_map(|entry| Some((format!("{name} {}", entry.name), translate(entry).err()?)))
            .collect()
    }

    #[test]
    fn every_shader_translates_to_opengl_or_is_never_built_there() {
        let mut found = Vec::new();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        shaders(&src, "", &mut found);
        assert!(found.len() > 25, "only {} shaders", found.len());
        let embedded = glsl::Version::Embedded {
            version: 310,
            is_webgl: false,
        };
        for version in [embedded, glsl::Version::Desktop(430)] {
            let failed: Vec<_> = found
                .iter()
                .flat_map(|(name, source)| untranslated(name, source, version))
                .collect();
            let names: BTreeSet<_> = failed.iter().map(|(name, _)| name.as_str()).collect();
            let known: BTreeSet<_> = NOT_BUILT.iter().map(|&(name, _)| name).collect();
            assert_eq!(names, known, "{version:?}: {failed:#?}");
        }
    }
}
