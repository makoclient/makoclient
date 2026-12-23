//! Beacon beams and end portals, which change with the time and the eye and so are built for every frame.

use std::f32::consts::PI;
use std::f64::consts::FRAC_PI_4;

use glam::{DVec2, DVec3, IVec3};
use mako_assets::TileSheet;

use crate::biome_colors::JavaRandom;
use crate::tile_mesh::{BeamSegment, SHEET_H, SHEET_W, TileVertex};

const SOLID_WIDTH: f64 = 0.2;
const HAZE_LOW: f64 = 0.2;
const HAZE_HIGH: f64 = 0.8;
const HAZE_ALPHA: f32 = 0.125;
const PORTAL_HEIGHT: f64 = 0.75;
const PORTAL_LAYERS: usize = 16;
const PORTAL_SEED: i64 = 31100;
/// Milliseconds in which the stars of a portal scroll past once.
const PORTAL_PERIOD: u64 = 700_000;
/// The vertices of a segment that are solid, and as many again that are haze.
pub(crate) const SEGMENT_PART: u32 = 24;

#[derive(Debug, Clone, PartialEq)]
pub struct Beam {
    pub at: [i32; 3],
    pub light: [f32; 2],
    pub segments: Vec<BeamSegment>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Portal {
    pub at: [i32; 3],
    pub light: [f32; 2],
}

#[derive(Debug, Clone, Copy)]
pub struct GlowMoment {
    pub ticks: f64,
    pub millis: u64,
    /// The middle of the near plane, which the client takes for the eye.
    pub eye: DVec3,
}

/// Texture coordinates count repeats of the whole texture.
#[derive(Debug, Default)]
pub struct GlowMesh {
    pub beams: Vec<TileVertex>,
    pub sky: Vec<TileVertex>,
    pub stars: Vec<TileVertex>,
    /// Place and size in the sheet of the textures of a beam, the sky and the stars.
    pub textures: [[f32; 4]; 3],
}

impl GlowMesh {
    pub fn is_empty(&self) -> bool {
        self.beams.is_empty() && self.sky.is_empty()
    }

    pub fn build(
        &mut self,
        sheet: &TileSheet,
        (beams, portals): (&[Beam], &[Portal]),
        origin: IVec3,
        moment: &GlowMoment,
    ) {
        self.beams.clear();
        self.sky.clear();
        self.stars.clear();
        self.textures = ["beam", "end_sky", "end_portal"].map(|name| {
            sheet.rect(name).map_or([0.0; 4], |r| {
                let [x, y, w, h] = [r.x, r.y, r.width, r.height].map(|v| v as f32);
                [x / SHEET_W, y / SHEET_H, w / SHEET_W, h / SHEET_H]
            })
        });
        for beam in beams {
            self.beam(beam, origin, moment.ticks);
        }
        for portal in portals {
            self.portal(portal, origin, moment);
        }
    }

    fn beam(&mut self, beam: &Beam, origin: IVec3, ticks: f64) {
        let base = (IVec3::from_array(beam.at) - origin).as_dvec3();
        let scroll = (-ticks * 0.2 - (-ticks * 0.1).floor()).rem_euclid(1.0) - 1.0;
        let turn = ticks * 0.025 * -1.5;
        let corner = |eighths: f64| {
            let (sin, cos) = (turn + eighths * FRAC_PI_4).sin_cos();
            DVec2::new(0.5 + cos * SOLID_WIDTH, 0.5 + sin * SOLID_WIDTH)
        };
        let solid = [(3.0, 1.0), (7.0, 5.0), (1.0, 7.0), (5.0, 3.0)]
            .map(|(from, to)| [corner(from), corner(to)]);
        let (l, h) = (HAZE_LOW, HAZE_HIGH);
        let haze = [[l, l, h, l], [h, h, l, h], [h, l, h, h], [l, h, l, l]]
            .map(|[ax, az, bx, bz]| [DVec2::new(ax, az), DVec2::new(bx, bz)]);
        for segment in &beam.segments {
            let height = f64::from(segment.to - segment.from);
            let low = base.with_y(f64::from(segment.from - origin.y));
            let [r, g, b] = segment.color;
            for (sides, repeats, alpha) in [(solid, 2.5, 1.0), (haze, 1.0, HAZE_ALPHA)] {
                let top = height * repeats + scroll;
                for [from, to] in sides {
                    let at = |p: DVec2, y: f64| low + DVec3::new(p.x, y, p.y);
                    push_quad(
                        &mut self.beams,
                        [at(from, height), at(from, 0.0), at(to, 0.0), at(to, height)],
                        [[1.0, top], [1.0, scroll], [0.0, scroll], [0.0, top]].map(DVec2::from),
                        ([r, g, b, alpha], beam.light),
                    );
                }
            }
        }
    }

    /// The client projects each layer onto a plane that lies deeper than the one before it.
    fn portal(&mut self, portal: &Portal, origin: IVec3, moment: &GlowMoment) {
        let corner = IVec3::from_array(portal.at).as_dvec3() + DVec3::Y * PORTAL_HEIGHT;
        let above = moment.eye.y - corner.y;
        if above <= 0.0 {
            return;
        }
        let scroll = (moment.millis % PORTAL_PERIOD) as f64 / PORTAL_PERIOD as f64;
        let eye = DVec2::new(moment.eye.x, moment.eye.z);
        let mut random = JavaRandom::new(PORTAL_SEED);
        for layer in 0..PORTAL_LAYERS {
            let (depth, scale, light) = match layer {
                0 => (65.0, 0.125, 0.1),
                _ => {
                    let depth = (PORTAL_LAYERS - layer) as f64;
                    let scale = if layer == 1 { 0.5 } else { 0.0625 };
                    (depth, scale, 1.0 / (depth as f32 + 1.0))
                }
            };
            let tint = [0.1, 0.4, 0.5].map(|least| (random.next_float() * 0.5 + least) * light);
            let [r, g, b] = if layer == 0 { [light; 3] } else { tint };
            // The rounding of the driver shows, as the angles are huge.
            let degrees = ((layer * layer * 4321 + layer * 9) * 2) as f32;
            let spin = DVec2::from_angle(f64::from(degrees * (PI / 180.0)));
            let half = DVec2::splat(0.5);
            let uv = |at: DVec2| {
                let seen = eye + (at - eye) * (above + depth) / above;
                (spin.rotate(-seen - half) + half) * scale + DVec2::new(0.0, scroll)
            };
            let corners = [(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)]
                .map(|(x, z)| corner + DVec3::new(x, 0.0, z));
            let uvs = corners.map(|c| uv(DVec2::new(c.x, c.z)));
            let whole = uvs[0].floor();
            let out = if layer == 0 {
                &mut self.sky
            } else {
                &mut self.stars
            };
            push_quad(
                out,
                corners.map(|c| c - origin.as_dvec3()),
                uvs.map(|uv| uv - whole),
                ([r, g, b, 1.0], portal.light),
            );
        }
    }
}

fn push_quad(
    out: &mut Vec<TileVertex>,
    corners: [DVec3; 4],
    uvs: [DVec2; 4],
    (color, light): ([f32; 4], [f32; 2]),
) {
    out.extend([0, 1, 2, 0, 2, 3].map(|i| TileVertex {
        position: corners[i].as_vec3().to_array(),
        uv: uvs[i].as_vec2().to_array(),
        color,
        light,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOMENT: GlowMoment = GlowMoment {
        ticks: 7.0,
        millis: 1234,
        eye: DVec3::new(0.5, 70.0, 0.5),
    };

    fn built(beams: &[Beam], portals: &[Portal], moment: &GlowMoment) -> GlowMesh {
        let sheet = TileSheet {
            image: mako_assets::Image {
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            },
            rects: Default::default(),
            font_widths: [0; 256],
        };
        let mut mesh = GlowMesh::default();
        mesh.build(&sheet, (beams, portals), IVec3::ZERO, moment);
        mesh
    }

    #[test]
    fn every_segment_is_a_solid_core_in_haze() {
        let segment = |from, to| BeamSegment {
            from,
            to,
            color: [1.0; 3],
        };
        let beam = Beam {
            at: [0, 64, 0],
            light: [1.0; 2],
            segments: vec![segment(64, 66), segment(66, 256)],
        };
        let mesh = built(&[beam], &[], &MOMENT);
        let part = SEGMENT_PART as usize;
        assert_eq!(mesh.beams.len(), 4 * part);
        assert!(mesh.beams[..part].iter().all(|v| v.color[3] == 1.0));
        assert!(
            mesh.beams[part..2 * part]
                .iter()
                .all(|v| v.color[3] == HAZE_ALPHA)
        );
    }

    #[test]
    fn a_portal_shows_its_layers_only_from_above() {
        let portal = Portal {
            at: [0, 64, 0],
            light: [1.0; 2],
        };
        let mesh = built(&[], &[portal], &MOMENT);
        assert_eq!(mesh.sky.len(), 6);
        assert_eq!(mesh.stars.len(), 6 * (PORTAL_LAYERS - 1));
        let below = GlowMoment {
            eye: DVec3::new(0.5, 60.0, 0.5),
            ..MOMENT
        };
        assert!(built(&[], &[portal], &below).is_empty());
    }
}
