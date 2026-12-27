//! Leashes as the 1.8.9 client draws them: two crossed ribbons between a mob and its holder.

use glam::Vec3;

use crate::entities::{EntityMesh, Layer, lamp_bytes};

const SEGMENTS: usize = 24;
const WIDTH: f32 = 0.025;
const COLOR: [f32; 3] = [0.5, 0.4, 0.3];
const DARK: f32 = 0.7;

/// Who holds a leash. Angles in degrees.
pub struct LeashHolder {
    pub at: Vec3,
    pub eye_height: f32,
    pub yaw: f32,
    pub pitch: f32,
    /// Frames, paintings and knots, which have no hand.
    pub hung: bool,
}

impl LeashHolder {
    fn hand(&self) -> Vec3 {
        let (sin, cos) = self.yaw.to_radians().sin_cos();
        let (down, flat) = self.pitch.to_radians().sin_cos();
        let (sin, cos, down) = if self.hung {
            (0.0, 0.0, -1.0)
        } else {
            (sin, cos, down)
        };
        self.at
            + Vec3::new(
                -cos * 0.7 - sin * 0.5 * flat,
                self.eye_height * 0.7 - down * 0.5 - 0.25,
                -sin * 0.7 + cos * 0.5 * flat,
            )
    }
}

/// The mob on a leash.
pub struct Leashed {
    pub at: Vec3,
    pub width: f32,
    pub height: f32,
    pub body_yaw: f32,
}

impl EntityMesh {
    pub fn leash(&mut self, mob: &Leashed, holder: &LeashHolder, lamp: [f32; 3]) {
        let (sin, cos) = (mob.body_yaw + 90.0).to_radians().sin_cos();
        let from = mob.at + Vec3::new(cos, 0.0, sin) * mob.width * 0.4;
        let reach = holder.hand() - from;
        let from = from - Vec3::Y * (1.6 - mob.height) * 0.5;
        let point = |i: usize| {
            let k = i as f32 / SEGMENTS as f32;
            let sag = (SEGMENTS - i) as f32 / 18.0 + 0.125;
            from + Vec3::new(reach.x * k, reach.y * (k * k + k) * 0.5 + sag, reach.z * k)
        };
        let ribbons = [
            [Vec3::ZERO, Vec3::new(WIDTH, WIDTH, 0.0)],
            [Vec3::new(0.0, WIDTH, 0.0), Vec3::new(WIDTH, 0.0, WIDTH)],
        ];
        for [low, high] in ribbons {
            for i in 0..SEGMENTS {
                let shade = if i % 2 == 1 { DARK } else { 1.0 };
                let [r, g, b] = COLOR.map(|c| c * shade);
                let (a, b_at) = (point(i), point(i + 1));
                // The client cuts its quads from the second to the third corner.
                let corners = [a + high, b_at + high, b_at + low, a + low];
                self.push_quad(
                    Layer::Living,
                    corners,
                    [[0.0; 2]; 4],
                    [r, g, b, 1.0],
                    [0.0; 2],
                    lamp_bytes(lamp),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leash_ends_in_the_hand_of_its_holder() {
        let mob = Leashed {
            at: Vec3::ZERO,
            width: 0.9,
            height: 1.6,
            body_yaw: -90.0,
        };
        let holder = LeashHolder {
            at: Vec3::new(4.0, 0.0, 0.0),
            eye_height: 1.0,
            yaw: 0.0,
            pitch: 0.0,
            hung: true,
        };
        let mut mesh = EntityMesh::default();
        mesh.leash(&mob, &holder, [1.0; 3]);
        let vertices = &mesh.batches[Layer::Living as usize].vertices;
        assert_eq!(vertices.len(), 2 * SEGMENTS * 4);
        let first = Vec3::from(vertices[3].pos);
        assert!((first - Vec3::new(0.36, 24.0 / 18.0 + 0.125, 0.0)).length() < 1e-5);
        let last = Vec3::from(vertices[(SEGMENTS - 1) * 4 + 2].pos);
        assert!((last - holder.hand() - Vec3::Y * 0.125).length() < 1e-5);
    }
}
