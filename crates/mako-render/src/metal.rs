//! Choices that only Metal, the graphics API of macOS, needs.

use std::ffi::OsString;
use std::time::Duration;

/// Pause after a frame of a hidden window: Metal refuses it at once, vsync or not.
pub(crate) const HIDDEN_PAUSE: Duration = Duration::from_millis(4);
/// Time that must be left over in a frame before its wait for a drawable moves.
const SPARE: Duration = Duration::from_millis(1);
/// Frames in a row that have to agree before the wait moves.
const AGREEING_FRAMES: u32 = 8;

/// What a window's surface is used for. On Metal it stays draw-only: its pictures can then keep
/// the compressed form the display reads, and a screenshot is drawn into a texture of its own.
pub(crate) fn surface_usage(
    backend: wgpu::Backend,
    offered: wgpu::TextureUsages,
) -> wgpu::TextureUsages {
    let copied = if backend == wgpu::Backend::Metal {
        wgpu::TextureUsages::empty()
    } else {
        offered & wgpu::TextureUsages::COPY_SRC
    };
    wgpu::TextureUsages::RENDER_ATTACHMENT | copied
}

/// Whether the graphics device can open before there is a window. wgpu is built with only Metal
/// on macOS, and every Metal adapter can draw to every window.
pub(crate) fn opens_without_window(backends: wgpu::Backends, macos: bool) -> bool {
    macos && backends.contains(wgpu::Backends::METAL)
}

/// Decides when to ask for the drawable of the next frame. With vsync Metal hands one out only
/// when the display has let go of an older one, so the wait is most of a refresh. Waiting at the
/// end of the frame before, instead of between reading the camera and drawing, shows newer input.
/// It also means waiting for the render thread, so a frame without time to spare keeps the old order.
pub(crate) struct DrawableAhead {
    allowed: bool,
    ahead: bool,
    agreeing: u32,
}

impl DrawableAhead {
    /// `switch` is `MAKO_EARLY_DRAWABLE`: `0` keeps the old order.
    pub(crate) fn new(backend: wgpu::Backend, switch: Option<OsString>) -> Self {
        Self {
            allowed: backend == wgpu::Backend::Metal && switch.is_none_or(|value| value != "0"),
            ahead: false,
            agreeing: 0,
        }
    }

    pub(crate) fn allowed(&self) -> bool {
        self.allowed
    }

    pub(crate) fn ahead(&self) -> bool {
        self.ahead
    }

    /// `blocked` is how long Metal held the drawable back, `render_thread` the time the render
    /// thread needs for a frame. Asking ahead waits for that thread first, so it is not counted then.
    pub(crate) fn waited(&mut self, blocked: Duration, render_thread: Duration) {
        if !self.allowed {
            return;
        }
        let needed = if self.ahead {
            SPARE
        } else {
            SPARE + render_thread
        };
        if (blocked >= needed) == self.ahead {
            self.agreeing = 0;
            return;
        }
        self.agreeing += 1;
        if self.agreeing >= AGREEING_FRAMES {
            self.ahead = !self.ahead;
            self.agreeing = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::Backend;

    #[test]
    fn only_a_metal_surface_is_draw_only() {
        use wgpu::TextureUsages;
        let offered = TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::COPY_SRC
            | TextureUsages::TEXTURE_BINDING;
        assert_eq!(
            surface_usage(Backend::Metal, offered),
            TextureUsages::RENDER_ATTACHMENT
        );
        for backend in [Backend::Dx12, Backend::Vulkan, Backend::Gl] {
            assert_eq!(
                surface_usage(backend, offered),
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC
            );
        }
        assert_eq!(
            surface_usage(Backend::Gl, TextureUsages::RENDER_ATTACHMENT),
            TextureUsages::RENDER_ATTACHMENT
        );
    }

    #[test]
    fn the_device_opens_early_only_on_macos() {
        use wgpu::Backends;
        assert!(opens_without_window(Backends::all(), true));
        assert!(opens_without_window(Backends::METAL, true));
        assert!(!opens_without_window(Backends::VULKAN, true));
        assert!(!opens_without_window(Backends::all(), false));
    }

    const MS: Duration = Duration::from_millis(1);

    fn wait_for(drawable: &mut DrawableAhead, frames: u32, blocked: Duration, thread: Duration) {
        for _ in 0..frames {
            drawable.waited(blocked, thread);
        }
    }

    #[test]
    fn the_drawable_is_fetched_ahead_only_with_time_to_spare() {
        let mut drawable = DrawableAhead::new(Backend::Metal, None);
        assert!(drawable.allowed() && !drawable.ahead());
        wait_for(&mut drawable, 100, 5 * MS, 5 * MS);
        assert!(!drawable.ahead());
        wait_for(&mut drawable, AGREEING_FRAMES - 1, 12 * MS, 2 * MS);
        assert!(!drawable.ahead());
        wait_for(&mut drawable, 1, 12 * MS, 2 * MS);
        assert!(drawable.ahead());
        wait_for(&mut drawable, 100, 2 * MS, 5 * MS);
        assert!(drawable.ahead());
        wait_for(&mut drawable, AGREEING_FRAMES, Duration::ZERO, 5 * MS);
        assert!(!drawable.ahead());
    }

    #[test]
    fn a_single_late_frame_does_not_move_the_wait() {
        let mut drawable = DrawableAhead::new(Backend::Metal, None);
        for _ in 0..20 {
            wait_for(&mut drawable, AGREEING_FRAMES - 1, 12 * MS, MS);
            wait_for(&mut drawable, 1, Duration::ZERO, MS);
        }
        assert!(!drawable.ahead());
        wait_for(&mut drawable, AGREEING_FRAMES, 12 * MS, MS);
        wait_for(&mut drawable, 1, Duration::ZERO, MS);
        wait_for(&mut drawable, 1, 12 * MS, MS);
        wait_for(&mut drawable, AGREEING_FRAMES - 1, Duration::ZERO, MS);
        assert!(drawable.ahead());
    }

    #[test]
    fn other_backends_and_the_switch_keep_the_old_order() {
        for (backend, switch) in [
            (Backend::Vulkan, None),
            (Backend::Dx12, None),
            (Backend::Metal, Some(OsString::from("0"))),
        ] {
            let mut drawable = DrawableAhead::new(backend, switch);
            assert!(!drawable.allowed());
            wait_for(&mut drawable, 100, 12 * MS, MS);
            assert!(!drawable.ahead());
        }
    }

    /// All shaders but the two of GPU culling, which needs the draw counts Metal does not have.
    const SHADERS: [(&str, &str); 27] = [
        ("blur", include_str!("blur.wgsl")),
        ("boxes", include_str!("boxes.wgsl")),
        ("clouds", include_str!("clouds.wgsl")),
        ("crack", include_str!("crack.wgsl")),
        ("depth_reset", include_str!("depth_reset.wgsl")),
        ("still", include_str!("still.wgsl")),
        (
            "entities",
            concat!(
                include_str!("entities.wgsl"),
                include_str!("entity_records.wgsl")
            ),
        ),
        ("lod", include_str!("lod.wgsl")),
        ("motion_blur", include_str!("motion_blur.wgsl")),
        ("outline", include_str!("outline.wgsl")),
        ("panorama", include_str!("panorama.wgsl")),
        ("particles", include_str!("particles.wgsl")),
        ("render_scale", include_str!("render_scale.wgsl")),
        ("screen_overlay", include_str!("screen_overlay.wgsl")),
        (
            "shader",
            concat!(include_str!("atlas.wgsl"), include_str!("shader.wgsl")),
        ),
        (
            "shader paged",
            concat!(
                include_str!("atlas_paged.wgsl"),
                include_str!("shader.wgsl")
            ),
        ),
        ("v774/terrain paged", crate::v774::PAGED_TERRAIN_SHADER),
        ("shadows", include_str!("shadows.wgsl")),
        ("sky", include_str!("sky.wgsl")),
        ("tiles", include_str!("tiles.wgsl")),
        ("ui", include_str!("ui.wgsl")),
        ("v774/end_flash", include_str!("v774/end_flash.wgsl")),
        ("v774/glow", include_str!("v774/entities/glow.wgsl")),
        ("v774/starfield", include_str!("v774/starfield.wgsl")),
        ("v774/terrain", crate::v774::TERRAIN_SHADER),
        ("water_overlay", include_str!("water_overlay.wgsl")),
        ("weather", include_str!("weather.wgsl")),
    ];

    #[test]
    fn every_shader_translates_to_metal() {
        use naga::back::msl;
        use naga::proc::{BoundsCheckPolicies, BoundsCheckPolicy};
        use naga::valid::{ValidationFlags, Validator};

        // Metal 2.3 comes with macOS 11, the first one on Apple Silicon. The rest is what wgpu asks.
        let options = msl::Options {
            lang_version: (2, 3),
            bounds_check_policies: BoundsCheckPolicies {
                index: BoundsCheckPolicy::Restrict,
                buffer: BoundsCheckPolicy::Restrict,
                image_load: BoundsCheckPolicy::Restrict,
                binding_array: BoundsCheckPolicy::Unchecked,
            },
            ..Default::default()
        };
        let v774_entities = crate::v774::entity_shader_source();
        let sources = SHADERS
            .into_iter()
            .chain([("v774/entities", v774_entities.as_str())]);
        for (name, source) in sources {
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let info = Validator::new(ValidationFlags::all(), msl::supported_capabilities())
                .validate(&module)
                .unwrap_or_else(|error| panic!("{name}: {error:?}"));
            let (_, written) = msl::write_string(&module, &info, &options, &Default::default())
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(written.entry_point_names.len(), module.entry_points.len());
            for entry_point in written.entry_point_names {
                assert!(entry_point.is_ok(), "{name}: {entry_point:?}");
            }
        }
    }
}
