//! Mako's HD capes. The side of a cape that is seen behind its wearer shows the current picture of the HD
//! cape, which lies on the entity sheet of 1.8.9. The other sides keep the cape's small picture.

use super::{Cell, EntityMeshV774, SHEET_HEIGHT, SHEET_SIZE, light_behind, quad_vertices};
use crate::entities::{HD_CAPE_FRONT, HD_CAPE_SCALE, HD_CAPES};
use crate::v774::mob_models::MobQuad;

/// The size of a cape's cell in texels of its small picture.
const CELL: [u32; 2] = [64, 64];
/// Where the side seen from behind lies in the small picture: its first texel and the one after its last.
const FRONT: [[f32; 2]; 2] = [
    [1.0, 1.0],
    [
        (1 + HD_CAPE_FRONT.0 / HD_CAPE_SCALE) as f32,
        (1 + HD_CAPE_FRONT.1 / HD_CAPE_SCALE) as f32,
    ],
];

/// One bit for each of the renderer's HD capes a mesh shows.
pub(super) type Shown = u16;
const _: () = assert!(HD_CAPES as u32 <= Shown::BITS);

fn is_front(quad: &MobQuad) -> bool {
    quad.uvs.iter().all(|uv| {
        (0..2).all(|i| {
            let texel = uv[i] * CELL[i] as f32;
            (FRONT[0][i]..=FRONT[1][i]).contains(&texel)
        })
    })
}

fn front_cell(index: u16) -> Cell {
    let (x, y) = crate::entities::hd_front_origin(index);
    let scale = HD_CAPE_SCALE as f32;
    Cell {
        origin: [
            x as f32 - FRONT[0][0] * scale,
            y as f32 - FRONT[0][1] * scale,
        ],
        size: CELL.map(|texels| texels as f32 * scale),
    }
}

impl EntityMeshV774 {
    /// Takes the side seen from behind out of `quads`, a cape with its small picture, and draws it with
    /// the picture of the HD cape `index`. What is left in `quads` is pushed as it was.
    pub fn push_hd_cape(
        &mut self,
        quads: &mut Vec<MobQuad>,
        index: u16,
        brightness: f32,
        alpha: f32,
    ) {
        if index >= HD_CAPES {
            return;
        }
        self.hd_capes |= 1 << index;
        let shading = self.lit(brightness);
        let [r, g, b] = self.light_tint.unwrap_or([1.0; 3]);
        let cell = front_cell(index);
        let front: Vec<MobQuad> = quads.iter().copied().filter(is_front).collect();
        quads.retain(|quad| !is_front(quad));
        for quad in &*self.posed(&front) {
            let shade = shading.of(quad.normal);
            let color = [shade * r, shade * g, shade * b, alpha];
            let Some(mut vertices) = quad_vertices(quad, cell, [color; 4], [0; 4]) else {
                continue;
            };
            light_behind(&mut vertices, quad, |normal| self.shade(normal));
            for vertex in &mut vertices {
                vertex.uv = on_classic_sheet(vertex.uv);
            }
            self.hd_vertices.extend(vertices);
        }
    }

    pub(crate) fn uses_hd_cape(&self, index: u16) -> bool {
        index < HD_CAPES && self.hd_capes & (1 << index) != 0
    }
}

fn on_classic_sheet([u, v]: [f32; 2]) -> [f32; 2] {
    [
        u * SHEET_SIZE as f32 / crate::entities::SHEET_WIDTH as f32,
        v * SHEET_HEIGHT as f32 / crate::entities::SHEET_HEIGHT as f32,
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::EntityVertex;
    use super::*;
    use crate::v774::mob_models::{MobPose, mob_model};

    fn cloak() -> Vec<MobQuad> {
        let pose = MobPose {
            accessories: 1,
            ..MobPose::default()
        };
        let mut quads = mob_model("minecraft:player").unwrap().quads(&pose);
        quads.retain(|quad| quad.part == "cloak");
        quads
    }

    fn texels(vertices: &[EntityVertex], size: [u32; 2]) -> Vec<[f32; 2]> {
        let texels = |uv: [f32; 2]| [0, 1].map(|i| (uv[i] * size[i] as f32 * 16.0).round() / 16.0);
        vertices.iter().map(|v| texels(v.uv)).collect()
    }

    #[test]
    fn only_the_side_seen_from_behind_shows_the_hd_picture_and_the_same_way_round() {
        let mut quads = cloak();
        let front: Vec<MobQuad> = quads.iter().copied().filter(is_front).collect();
        assert_eq!(front.len(), 1);
        let mut small = EntityMeshV774::default();
        small.push(&front, false, 0, CELL, 1.0, false);
        let mut mesh = EntityMeshV774::default();
        mesh.push_hd_cape(&mut quads, 1, 1.0, 1.0);
        assert_eq!(quads.len(), 5);
        let small = texels(&small.vertices(), [SHEET_SIZE, SHEET_HEIGHT]);
        let hd = texels(
            &mesh.hd_vertices,
            [crate::entities::SHEET_WIDTH, crate::entities::SHEET_HEIGHT],
        );
        let (x, y) = crate::entities::hd_front_origin(1);
        for (small, hd) in small.iter().zip(&hd) {
            for (i, at) in [x, y].into_iter().enumerate() {
                assert_eq!(hd[i], at as f32 + (small[i] - 1.0) * 15.0);
            }
        }
    }

    #[test]
    fn a_mesh_knows_which_hd_capes_it_shows_until_it_is_cleared() {
        let mut mesh = EntityMeshV774::default();
        mesh.push_hd_cape(&mut Vec::new(), 2, 1.0, 1.0);
        mesh.push_hd_cape(&mut Vec::new(), HD_CAPES, 1.0, 1.0);
        let shown: Vec<u16> = (0..=HD_CAPES).filter(|&i| mesh.uses_hd_cape(i)).collect();
        assert_eq!(shown, [2]);
        mesh.clear();
        assert!(!mesh.uses_hd_cape(2));
    }
}
