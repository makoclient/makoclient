//! Decides whether one of our pictures is the real client's, up to the rounding of edges.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use crate::pixels::View;
use crate::{Result, traces};

/// Channel difference that rounding alone can explain.
const ROUNDING: u8 = 2;

pub struct Verdict {
    /// All shares are of the pixels that show something in either picture.
    pub exact: f64,
    /// Off by more than rounding, which edges do: OpenGL and wgpu round those of triangles and texels differently.
    pub edges: f64,
    /// Those edges whose colour the other picture does not show right beside them either.
    pub strays: f64,
    /// Off together with all their neighbours, which edges hardly ever are.
    pub patches: f64,
}

pub fn difference(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
}

/// `background`: a colour that shows nothing, if the picture has one.
pub fn judge(view: &View, ours: &[[u8; 3]], background: Option<[u8; 3]>) -> Verdict {
    let pairs = || ours.iter().copied().zip(view.pixels.iter().copied());
    let empty = |pixel: [u8; 3]| background.is_some_and(|b| difference(pixel, b) <= 1);
    let shown = pairs().filter(|(a, b)| !(empty(*a) && empty(*b))).count();
    let share = |count: usize| count as f64 / shown.max(1) as f64;
    let wrong: Vec<bool> = pairs().map(|(a, b)| difference(a, b) > ROUNDING).collect();
    let (width, height) = (view.width as usize, view.height as usize);
    let patches = (1..height - 1)
        .flat_map(|y| (1..width - 1).map(move |x| y * width + x))
        .filter(|i| (0..3).all(|row| wrong[i + row * width - width - 1..][..3] == [true; 3]));
    let beside = |pixel: [u8; 3], other: &[[u8; 3]], i: usize| {
        let (x, y) = (i % width, i / width);
        (y.saturating_sub(1)..(y + 2).min(height))
            .flat_map(|y| (x.saturating_sub(1)..(x + 2).min(width)).map(move |x| y * width + x))
            .any(|near| difference(pixel, other[near]) <= ROUNDING)
    };
    let strays = (0..wrong.len()).filter(|&i| {
        wrong[i] && !(beside(ours[i], &view.pixels, i) && beside(view.pixels[i], ours, i))
    });
    Verdict {
        exact: 1.0 - share(pairs().filter(|(a, b)| difference(*a, *b) > 0).count()),
        edges: share(wrong.iter().filter(|w| **w).count()),
        strays: share(strays.count()),
        patches: share(patches.count()),
    }
}

fn save(path: &Path, view: &View, pixels: impl Iterator<Item = [u8; 3]>) -> Result {
    let mut encoder = png::Encoder::new(File::create(path)?, view.width, view.height);
    encoder.set_color(png::ColorType::Rgb);
    let bytes: Vec<u8> = pixels.flatten().collect();
    encoder.write_header()?.write_image_data(&bytes)?;
    Ok(())
}

/// Saves our picture, the real one and their difference.
pub fn save_all(folder: &Path, name: &str, view: &View, ours: &[[u8; 3]]) -> Result {
    let file = |kind| folder.join(format!("{name}-{kind}.png"));
    save(&file("ours"), view, ours.iter().copied())?;
    save(&file("real"), view, view.pixels.iter().copied())?;
    let pairs = ours.iter().zip(&view.pixels);
    save(
        &file("diff"),
        view,
        pairs.map(|(a, b)| [difference(*a, *b).saturating_mul(8); 3]),
    )
}

/// Pictures that rounding decides: faces lie exactly in each other, a pixel of the portal covers many stars, and the
/// shine of the bottle is the sum of three rounded colours.
const TIES: [&str; 8] = [
    "book-0-1",
    "end-portal-0",
    "hurt-suit-1",
    "shiny-leather-1",
    "shiny-iron-1",
    "shiny-diamond-1",
    "shiny-gold-1",
    "xp-bottle-0",
];

/// Judges the pictures of single objects and keeps those that differ.
pub struct Gallery {
    folder: PathBuf,
    only: Option<String>,
    wrong: usize,
    count: usize,
}

impl Gallery {
    /// Shares of the object's pixels that may differ, see [`Verdict`].
    const EDGE_SHARE: f64 = 0.03;
    /// For pictures full of texel edges, such as skins of noise, as long as few of them are strays.
    const BUSY_EDGE_SHARE: f64 = 0.12;
    const STRAY_SHARE: f64 = 0.02;
    const PATCH_SHARE: f64 = 0.002;
    /// How much more of a picture of [`TIES`] may differ.
    const TIE_SLACK: f64 = 3.5;

    pub fn new(name: &str) -> Result<Self> {
        let folder = traces().join(name);
        if folder.exists() {
            fs::remove_dir_all(&folder)?;
        }
        fs::create_dir_all(&folder)?;
        Ok(Self {
            folder,
            only: std::env::var("MAKO_MESH_SCENE").ok(),
            wrong: 0,
            count: 0,
        })
    }

    pub fn wants(&self, view: &View) -> bool {
        self.only
            .as_ref()
            .is_none_or(|only| view.name.contains(only))
    }

    /// The first pixel of a picture shows only the background.
    pub fn show(&mut self, view: &View, ours: &[[u8; 3]]) -> Result {
        self.count += 1;
        let verdict = judge(view, ours, Some(view.pixels[0]));
        let slack = if TIES.contains(&view.name.as_str()) {
            Self::TIE_SLACK
        } else {
            1.0
        };
        let only_edges = verdict.edges <= Self::EDGE_SHARE
            || verdict.edges <= Self::BUSY_EDGE_SHARE
                && verdict.strays <= Self::STRAY_SHARE * slack;
        if only_edges && verdict.patches <= Self::PATCH_SHARE * slack {
            return Ok(());
        }
        self.wrong += 1;
        println!(
            "{:<32} exact {:6.2}%  edges {:5.2}%  strays {:5.2}%  in patches {:6.3}%",
            view.name,
            verdict.exact * 100.0,
            verdict.edges * 100.0,
            verdict.strays * 100.0,
            verdict.patches * 100.0
        );
        save_all(&self.folder, &view.name, view, ours)
    }

    pub fn close(self) -> Result {
        let Self { wrong, count, .. } = self;
        assert!(count > 0, "nothing was compared");
        assert!(
            wrong == 0,
            "{wrong} of {count} pictures differ, see {}",
            self.folder.display()
        );
        Ok(())
    }
}
