//! The shine over enchanted items in the menus of the 1.8.9 client.

use mako_assets::{GUI_ATLAS_HEIGHT, GUI_ATLAS_SIZE};

use super::{Ui, UiVertex};
use crate::item_glint::TILES;

type Corners = [[f32; 2]; 4];

const SHAPE: f32 = 6.0;

fn in_gui([u, v]: [f32; 2]) -> [f32; 2] {
    [u / GUI_ATLAS_SIZE as f32, v / GUI_ATLAS_HEIGHT as f32]
}

impl Ui {
    /// Shines wherever one of the `masks` in the picture of the menus shows something. `atlas`:
    /// the place of the texture in the atlas of the client, which decides how the shine lies.
    pub fn shine(&mut self, x: f32, y: f32, pos: &Corners, masks: [&Corners; 2], atlas: &Corners) {
        let s = self.scale;
        let color = self.glint_tint.map(|c| (c * 255.0).round() / 255.0);
        for i in 0..4 {
            self.vertices.push(UiVertex {
                pos: [(x + pos[i][0]) * s, (y + pos[i][1]) * s],
                uv: in_gui(masks[0][i]),
                color,
                local: atlas[i].map(|at| at * TILES),
                half: in_gui(masks[1][i]),
                shape: [0.0, SHAPE],
                clip: self.clip,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: Corners = [[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0]];

    #[test]
    fn the_shine_lies_on_the_item_and_repeats_over_the_atlas() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 2.0);
        let atlas = SQUARE.map(|[u, v]| [u + 48.0, v]);
        ui.shine(3.0, 4.0, &SQUARE, [&SQUARE; 2], &atlas);
        assert_eq!(ui.index_count(), 6);
        assert_eq!(ui.vertices[2].pos, [38.0, 40.0]);
        assert_eq!(ui.vertices[2].local, [1.0, 0.25]);
        assert_eq!(ui.vertices[2].uv, ui.vertices[2].half);
    }

    #[test]
    fn the_tint_colours_the_shine_and_bad_ones_are_ignored() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.set_glint_tint([0.2, 1.0, 0.0]);
        ui.shine(0.0, 0.0, &SQUARE, [&SQUARE; 2], &SQUARE);
        assert!(ui.vertices.iter().all(|v| v.color == [0.2, 1.0, 0.0, 1.0]));
        ui.set_glint_tint([f32::INFINITY, 0.0, 0.0]);
        assert_eq!(ui.glint_tint, super::super::VANILLA_GLINT_TINT);
    }
}
