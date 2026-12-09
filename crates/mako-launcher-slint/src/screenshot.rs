use crate::{Page, new_app};
use anyhow::{Context, Result, anyhow};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::rc::Rc;

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

pub fn run(out: &Path, page: Page, width: u32, height: u32) -> Result<()> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless {
        window: window.clone(),
    }))
    .map_err(|error| anyhow!("set the headless platform: {error}"))?;

    let app = new_app()?;
    app.set_page(page);
    app.show().context("show the headless window")?;
    window.set_size(PhysicalSize::new(width, height));
    slint::platform::update_timers_and_animations();

    let mut pixels = vec![Rgb8Pixel::default(); width as usize * height as usize];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    app.hide().context("hide the headless window")?;

    write_png(out, width, height, &pixels).with_context(|| format!("write {}", out.display()))
}

fn write_png(out: &Path, width: u32, height: u32, pixels: &[Rgb8Pixel]) -> Result<()> {
    if let Some(dir) = out.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let bytes: Vec<u8> = pixels
        .iter()
        .flat_map(|pixel| [pixel.r, pixel.g, pixel.b])
        .collect();
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(out)?), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&bytes)?;
    writer.finish()?;
    Ok(())
}
