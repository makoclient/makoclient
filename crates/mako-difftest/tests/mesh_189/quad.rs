//! The common form both renderers' block quads are compared in, and the decoder of our packed vertices.

use mako_assets::{BlockAtlas, UvRect};
use mako_render::block_models::ModelSet;
use mako_render::mesher::{PASS_CUTOUT, PASS_OPAQUE, PASS_TRANSLUCENT, SectionMesh};
use mako_render::vertex::{FACE_CROSS, PackedVertex, UNMIPPED_TILES};
use mako_world::blocks::render_tables;

use crate::Result;

/// Vanilla's four block layers, in the order of its `RenderLayer` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Solid,
    CutoutMipped,
    Cutout,
    Translucent,
}

impl Layer {
    pub fn from_ordinal(ordinal: u8) -> Result<Self> {
        Ok(match ordinal {
            0 => Self::Solid,
            1 => Self::CutoutMipped,
            2 => Self::Cutout,
            3 => Self::Translucent,
            _ => return Err("unknown render layer".into()),
        })
    }
}

/// Position in blocks from the section corner, texture coordinate in 1/16 of the sprite, colour
/// (tint x face shade x occlusion) from 0 to 255 and light in 1/16 levels.
#[derive(Debug, Clone, Copy, Default)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 3],
    pub sky: f32,
    pub block: f32,
}

#[derive(Debug, Clone)]
pub struct Quad {
    pub sprite: String,
    pub layer: Layer,
    pub vertices: [Vertex; 4],
}

impl Quad {
    pub fn normal(&self) -> [f32; 3] {
        let v = &self.vertices;
        let a: [f32; 3] = std::array::from_fn(|i| v[2].pos[i] - v[0].pos[i]);
        let b: [f32; 3] = std::array::from_fn(|i| v[3].pos[i] - v[1].pos[i]);
        let n = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let len = n.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-9);
        n.map(|c| c / len)
    }

    /// The back of a cross, which shows the texture unmirrored too.
    fn back(&self) -> Self {
        let mut back = self.clone();
        back.vertices.reverse();
        for vertex in &mut back.vertices {
            vertex.uv[0] = 16.0 - vertex.uv[0];
        }
        back
    }

    /// The block cell the quad belongs to: the cell just behind its centre.
    pub fn cell(&self) -> [i32; 3] {
        let normal = self.normal();
        std::array::from_fn(|i| {
            let mid = self.vertices.iter().map(|v| v.pos[i]).sum::<f32>() / 4.0;
            ((mid - normal[i] * 0.01).floor() as i32).clamp(0, 15)
        })
    }
}

// The next four functions mirror `vs_main` in crates/mako-render/src/shader.wgsl.

fn corner_uv(face: u32, corner: u32) -> [f32; 2] {
    let hi = (corner >> 1 & 1) as f32;
    let lo = ((corner + 1) >> 1 & 1) as f32;
    match face {
        0 => [lo, 1.0 - hi],
        1 => [lo, hi],
        _ => [hi, lo],
    }
}

fn rotate_uv([u, v]: [f32; 2], rotation: u32) -> [f32; 2] {
    match rotation {
        1 => [v, 1.0 - u],
        2 => [1.0 - u, 1.0 - v],
        3 => [1.0 - v, u],
        _ => [u, v],
    }
}

fn face_shade(face: u32) -> f32 {
    match face {
        1 => 0.5,
        2 | 3 => 0.8,
        4 | 5 => 0.6,
        _ => 1.0,
    }
}

fn shaded(tint: u32, shade: f32) -> [f32; 3] {
    [16, 8, 0].map(|shift| (tint >> shift & 0xFF) as f32 * shade)
}

/// Turns our tile numbers and 0 to 1 coordinates into sprites and their texels.
pub struct Tiles<'a> {
    pub models: &'a ModelSet,
    pub atlas: &'a BlockAtlas,
}

struct Tile {
    name: String,
    rect: UvRect,
    side: [f32; 2],
}

impl Tiles<'_> {
    fn get(&self, tile: u32) -> Tile {
        let tile = (tile % UNMIPPED_TILES) as usize;
        let name = tile
            .checked_sub(self.models.first_extra_tile())
            .and_then(|i| self.models.extra_textures().get(i))
            .or_else(|| render_tables().texture_names().get(tile))
            .cloned()
            .unwrap_or_else(|| format!("tile {tile}"));
        let whole = UvRect {
            u0: 0.0,
            v0: 0.0,
            u1: 1.0,
            v1: 1.0,
        };
        Tile {
            rect: self.atlas.tiles.get(&name).copied().unwrap_or(whole),
            side: [self.atlas.image.width, self.atlas.image.height].map(|v| v as f32),
            name,
        }
    }
}

impl Tile {
    /// Where the shader samples, in 1/16 of the tile's cell in the atlas.
    fn texel(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        let UvRect { u0, v0, u1, v1 } = self.rect;
        let scale = 16.0 / self.rect.cell(self.side[0] as u32).2 as f32;
        [(u0, u1, u, self.side[0]), (v0, v1, v, self.side[1])].map(|(from, to, t, side)| {
            ((from + (to - from) * t) * side - (from * side).floor()) * scale
        })
    }
}

fn decode_model(raw: &[PackedVertex], layer: Layer, mesh: &SectionMesh, tiles: &Tiles) -> Quad {
    let tile = tiles.get(raw[0].unpack_model().tile);
    Quad {
        sprite: tile.name.clone(),
        layer,
        vertices: std::array::from_fn(|i| {
            let f = raw[i].unpack_model();
            Vertex {
                pos: raw[i].model_position(),
                uv: tile.texel([f.u as f32 / 64.0, f.v as f32 / 64.0]),
                color: shaded(mesh.tints[f.tint as usize], f.brightness() as f32 / 255.0),
                sky: f.sky as f32,
                block: f.block as f32,
            }
        }),
    }
}

fn decode_face(
    raw: &[PackedVertex],
    layer: Layer,
    mesh: &SectionMesh,
    tiles: &Tiles,
    out: &mut Vec<Quad>,
) {
    let first = raw[0].unpack();
    let has_overlay = first.overlay != 0;
    let quad = |tile: u32, tinted: bool, layer: Layer| {
        let tile = tiles.get(tile);
        let vertices = std::array::from_fn(|i| {
            let f = raw[i].unpack();
            let corner = || rotate_uv(corner_uv(f.face, f.corner), f.rotation);
            let free = raw[i].free_uv().map(|uv| uv.map(|t| t as f32 / 256.0));
            let tint = if tinted {
                mesh.tints[f.tint as usize]
            } else {
                0xFF_FFFF
            };
            Vertex {
                pos: raw[i].local_position(),
                uv: tile.texel(free.unwrap_or_else(corner)),
                color: shaded(tint, face_shade(f.face) * (1.0 - 0.2 * f.ao as f32)),
                sky: f.sky as f32,
                block: f.block as f32,
            }
        });
        Quad {
            sprite: tile.name,
            layer,
            vertices,
        }
    };
    out.push(quad(first.tile, !has_overlay, layer));
    if has_overlay {
        out.push(quad(first.overlay, true, Layer::CutoutMipped));
    }
}

/// Every quad of our mesh as the pipelines draw it: the cutout pass shows both sides of crosses, so
/// those become two quads.
pub fn decode(mesh: &SectionMesh, tiles: &Tiles) -> Vec<Quad> {
    let mut out = Vec::with_capacity(mesh.quad_count());
    for (pass, layer) in [
        (PASS_OPAQUE, Layer::Solid),
        (PASS_CUTOUT, Layer::CutoutMipped),
        (PASS_TRANSLUCENT, Layer::Translucent),
    ] {
        for raw in mesh.pass(pass).as_chunks::<4>().0 {
            let tile = if raw[0].is_model() {
                raw[0].unpack_model().tile
            } else {
                raw[0].unpack().tile
            };
            let layer = if pass == PASS_CUTOUT && tile >= UNMIPPED_TILES {
                Layer::Cutout
            } else {
                layer
            };
            if raw[0].is_model() {
                out.push(decode_model(raw, layer, mesh, tiles));
                continue;
            }
            let start = out.len();
            decode_face(raw, layer, mesh, tiles, &mut out);
            if pass == PASS_CUTOUT && raw[0].unpack().face == FACE_CROSS {
                let backs: Vec<Quad> = out[start..].iter().map(Quad::back).collect();
                out.extend(backs);
            }
        }
    }
    out
}
