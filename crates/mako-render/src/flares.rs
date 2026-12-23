//! Shapes of plain light that the 1.8.9 client adds to the picture: lightning and the rays of a dying dragon.

use glam::{Mat4, Vec3};
use mako_physics::JavaRandom;

use crate::entities::{EntityMesh, EntityVertex, Layer, lamp_bytes};
use crate::ui::Color;

/// Marks quads of the glowing layers without a texture, see `fs_emissive` in entities.wgsl.
const PLAIN: u8 = 8;
const BOLT: Color = [0.45, 0.45, 0.5, 0.3];
const BOLT_STEPS: usize = 8;
const BOLT_STEP: f32 = 16.0;
const RAY_SEED: i64 = 432;
const DEATH_TICKS: f32 = 200.0;

/// Front faces turn counterclockwise, as in the client.
fn faces(corners: &[(Vec3, Color); 4], eye: Vec3) -> bool {
    let [a, b, c, _] = corners.map(|(at, _)| at);
    (b - a).cross(c - a).dot(eye - a) > 0.0
}

impl EntityMesh {
    fn flare(&mut self, layer: Layer, corners: [(Vec3, Color); 4], lamp: [f32; 3]) {
        if self.eye.is_some_and(|eye| !faces(&corners, eye)) {
            return;
        }
        let [r, g, b, _] = lamp_bytes(lamp);
        let vertices = corners.map(|(pos, color)| EntityVertex {
            pos: pos.to_array(),
            uv: [0.0; 2],
            color,
            extra: [0.0; 2],
            lamp: [r, g, b, PLAIN],
        });
        self.batches[layer as usize]
            .vertices
            .extend_from_slice(&vertices);
    }

    /// The bolt of a lightning that struck at `at`.
    pub fn lightning(&mut self, at: Vec3, seed: i64, lamp: [f32; 3]) {
        let mut random = JavaRandom::new(seed);
        let mut path = [[0.0f32; 2]; BOLT_STEPS];
        let mut top = [0.0; 2];
        for node in path.iter_mut().rev() {
            *node = top;
            top = top.map(|v| v + (random.next_int(11) - 5) as f32);
        }
        for layer in 0..4 {
            let mut random = JavaRandom::new(seed);
            for branch in 0..3 {
                let (first, last) = match branch {
                    0 => (7, 0),
                    _ => (7 - branch, 5 - branch),
                };
                let spread = if branch == 0 { 5 } else { 15 };
                let half = |step: f32| {
                    let half = 0.1 + layer as f32 * 0.2;
                    if branch == 0 {
                        half * (step * 0.1 + 1.0)
                    } else {
                        half
                    }
                };
                let mut below = [0, 1].map(|i| path[first][i] - top[i]);
                for step in (last..=first).rev() {
                    let above = below;
                    below = below.map(|v| v + (random.next_int(spread * 2 + 1) - spread) as f32);
                    let low = step as f32;
                    let ring = |[x, z]: [f32; 2], half: f32, height: f32| {
                        [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[sx, sz]| {
                            at + Vec3::new(
                                0.5 + sx * half + x,
                                height * BOLT_STEP,
                                0.5 + sz * half + z,
                            )
                        })
                    };
                    let bottom = ring(below, half(low - 1.0), low);
                    let top = ring(above, half(low), low + 1.0);
                    for i in 0..4 {
                        let next = (i + 1) % 4;
                        let corners = [bottom[i], top[i], top[next], bottom[next]];
                        self.flare(Layer::Emissive, corners.map(|p| (p, BOLT)), lamp);
                    }
                }
            }
        }
    }

    /// The rays out of a dragon that has been dying for `ticks`.
    pub(crate) fn dragon_rays(&mut self, place: Mat4, ticks: f32, lamp: [f32; 3]) {
        let done = ticks / DEATH_TICKS;
        let fade = ((done - 0.8) / 0.2).max(0.0);
        let mut random = JavaRandom::new(RAY_SEED);
        let mut m = place * Mat4::from_translation(Vec3::new(0.0, -1.0, -2.0));
        let count = (done + done * done) / 2.0 * 60.0;
        let core = [1.0, 1.0, 1.0, (255.0 * (1.0 - fade)).floor() / 255.0];
        let rim = [1.0, 0.0, 1.0, 0.0];
        for _ in 0..count.max(0.0).ceil() as usize {
            for turn in [
                Mat4::from_rotation_x,
                Mat4::from_rotation_y,
                Mat4::from_rotation_z,
                Mat4::from_rotation_x,
                Mat4::from_rotation_y,
            ] {
                m *= turn((random.next_float() * 360.0).to_radians());
            }
            m *= Mat4::from_rotation_z((random.next_float() * 360.0 + done * 90.0).to_radians());
            let long = random.next_float() * 20.0 + 5.0 + fade * 10.0;
            let wide = random.next_float() * 2.0 + 1.0 + fade * 2.0;
            let at = |x: f32, y: f32, z: f32| m.transform_point3(Vec3::new(x, y, z));
            let rim = [
                at(-0.866 * wide, long, -0.5 * wide),
                at(0.866 * wide, long, -0.5 * wide),
                at(0.0, long, wide),
            ]
            .map(|at| (at, rim));
            let core = (at(0.0, 0.0, 0.0), core);
            for i in 0..3 {
                let next = rim[(i + 1) % 3];
                self.flare(Layer::Flare, [core, rim[i], next, next], lamp);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bolt_has_a_trunk_and_two_branches_in_four_layers() {
        let mut mesh = EntityMesh::default();
        mesh.lightning(Vec3::ZERO, 1, [1.0; 3]);
        let quads = mesh.batches[Layer::Emissive as usize].vertices.len() / 4;
        assert_eq!(quads, 4 * 4 * (8 + 3 + 3));
    }

    #[test]
    fn a_dying_dragon_shines_more_and_more() {
        let rays = |ticks| {
            let mut mesh = EntityMesh::default();
            mesh.dragon_rays(Mat4::IDENTITY, ticks, [1.0; 3]);
            mesh.batches[Layer::Flare as usize].vertices.len() / 12
        };
        assert_eq!((rays(0.0), rays(100.0), rays(200.0)), (0, 23, 60));
    }
}
