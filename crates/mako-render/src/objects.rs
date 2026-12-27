use glam::{Mat4, Vec3};
use mako_assets::MobTexture;

use crate::entities::{EntityMesh, HeldItem, Layer, sheet_uv};
use crate::mob_model::texture_origin;
use mako_physics::{copy_offsets, stack_copies};

const FLAT_ITEM_SIZE: f32 = 0.5;
const BLOCK_ITEM_SIZE: f32 = 0.25;
const RESTING_LIFT: f32 = 0.02;
const GUARDIAN_BEAM_RADIUS: f32 = 0.282;
const GUARDIAN_BEAM_TILES: f32 = 2.5;
const GUARDIAN_BEAM_SEGMENTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintingArt {
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
}

const fn art(width: u32, height: u32, x: u32, y: u32) -> PaintingArt {
    PaintingArt {
        width,
        height,
        x,
        y,
    }
}

pub const PAINTING_ART: [PaintingArt; 26] = [
    art(16, 16, 0, 0),
    art(16, 16, 16, 0),
    art(16, 16, 32, 0),
    art(16, 16, 48, 0),
    art(16, 16, 64, 0),
    art(16, 16, 80, 0),
    art(16, 16, 96, 0),
    art(32, 16, 0, 32),
    art(32, 16, 32, 32),
    art(32, 16, 64, 32),
    art(32, 16, 96, 32),
    art(32, 16, 128, 32),
    art(16, 32, 0, 64),
    art(16, 32, 16, 64),
    art(32, 32, 0, 128),
    art(32, 32, 32, 128),
    art(32, 32, 64, 128),
    art(32, 32, 96, 128),
    art(32, 32, 128, 128),
    art(32, 32, 160, 128),
    art(64, 32, 0, 96),
    art(64, 64, 0, 192),
    art(64, 64, 64, 192),
    art(64, 64, 128, 192),
    art(64, 48, 192, 64),
    art(64, 48, 192, 112),
];

const HANGING_OFFSET: f32 = 0.46875;

pub fn facing(direction: u8) -> Vec3 {
    match direction & 3 {
        0 => Vec3::Z,
        1 => Vec3::NEG_X,
        2 => Vec3::NEG_Z,
        _ => Vec3::X,
    }
}

pub fn xp_icon(count: i16) -> u8 {
    match count {
        2477.. => 10,
        1237..=2476 => 9,
        617..=1236 => 8,
        307..=616 => 7,
        149..=306 => 6,
        73..=148 => 5,
        37..=72 => 4,
        17..=36 => 3,
        7..=16 => 2,
        3..=6 => 1,
        _ => 0,
    }
}

/// `left`: ticks on the fuse, with the one that is running out.
pub fn tnt_swell(left: f32) -> f32 {
    let f = (1.0 - left / 10.0).clamp(0.0, 1.0);
    1.0 + f * f * f * f * 0.3
}

/// How much white the block flashes with. `timer`: whole ticks on the fuse.
pub fn tnt_flash(timer: f32) -> f32 {
    f32::from(u8::from(timer.max(0.0) as i32 / 5 % 2 == 0))
}

pub fn painting_center(block: Vec3, art: &PaintingArt, direction: u8) -> Vec3 {
    let f = facing(direction);
    let r = (-f).cross(Vec3::Y);
    let lateral = if art.width.is_multiple_of(32) {
        0.5
    } else {
        0.0
    };
    let lift = if art.height.is_multiple_of(32) {
        0.5
    } else {
        0.0
    };
    block + Vec3::splat(0.5) - f * HANGING_OFFSET + r * lateral + Vec3::Y * lift
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CartTilt {
    pub yaw: f32,
    pub pitch: f32,
    pub wobble: f32,
}

pub fn wobble_degrees(hit: f32, damage: f32, direction: i32) -> f32 {
    if hit <= 0.0 {
        return 0.0;
    }
    hit.sin() * hit * damage.max(0.0) / 10.0 * direction.signum() as f32
}

const FIRE_WIDTH: f32 = 1.4;
const FIRE_HALF_WIDTH: f32 = 0.5;
const FIRE_HEIGHT: f32 = 1.4;
const FIRE_STEP: f32 = 0.45;
const FIRE_TAPER: f32 = 0.9;
const FIRE_NEAR: f32 = 0.3;
const FIRE_NEAR_STEP: f32 = 0.02;
const FIRE_DEPTH_STEP: f32 = 0.03;
const FIRE_FRAMES: u64 = 32;
const FIRE_CELL: f32 = 16.0;
const MAX_FIRE_LAYERS: usize = 64;

impl EntityMesh {
    #[allow(clippy::too_many_arguments)]
    fn front_quad(
        &mut self,
        center: Vec3,
        r: Vec3,
        u: Vec3,
        half: (f32, f32),
        origin: (u32, u32),
        rect: [f32; 4],
        color: [f32; 4],
        extra: [f32; 2],
    ) {
        let (hr, hu) = (r * half.0, u * half.1);
        let corners = [
            center + hr - hu,
            center - hr - hu,
            center - hr + hu,
            center + hr + hu,
        ];
        let [u0, v0, u1, v1] = rect;
        let uv = [
            sheet_uv(origin, u1, v1),
            sheet_uv(origin, u0, v1),
            sheet_uv(origin, u0, v0),
            sheet_uv(origin, u1, v0),
        ];
        self.quad(Layer::Model, corners, uv, color, extra);
    }

    pub fn block_cube(
        &mut self,
        base: Vec3,
        held: &HeldItem<'_>,
        scale: f32,
        lamp: [f32; 3],
        flash: f32,
    ) {
        let m = Mat4::from_translation(base + Vec3::Y * (scale / 2.0))
            * Mat4::from_scale(Vec3::splat(scale))
            * Mat4::from_translation(Vec3::splat(-0.5));
        self.held_lit(m, held, lamp, -flash);
    }

    pub fn item_entity_facing(
        &mut self,
        base: Vec3,
        bob: f32,
        held: &HeldItem<'_>,
        basis: (Vec3, Vec3, Vec3),
        lamp: [f32; 3],
    ) {
        let center = base + Vec3::Y * (crate::object_hung::ITEM_LIFT + bob);
        self.sprite(center, held, FLAT_ITEM_SIZE, basis, lamp);
    }

    pub fn item_entity_resting(
        &mut self,
        base: Vec3,
        yaw: f32,
        count: u8,
        held: &HeldItem<'_>,
        lamp: [f32; 3],
    ) {
        let flat = !held.model.block;
        let copies = stack_copies(count);
        let offsets = copy_offsets(copies, flat);
        if flat {
            let lowest = offsets
                .iter()
                .take(copies)
                .map(|o| o[2])
                .fold(0.0_f32, f32::min);
            let lying = Mat4::from_translation(base + Vec3::Y * (RESTING_LIFT - lowest))
                * Mat4::from_rotation_y(yaw)
                * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
            for offset in offsets.iter().take(copies) {
                let m = lying
                    * Mat4::from_translation(Vec3::from(*offset))
                    * Mat4::from_scale(Vec3::splat(FLAT_ITEM_SIZE))
                    * Mat4::from_translation(Vec3::splat(-0.5));
                self.held_lit(m, held, lamp, 0.0);
            }
        } else {
            let bottom = held
                .model
                .quads
                .iter()
                .flat_map(|quad| quad.corners)
                .map(|corner| corner[1])
                .fold(f32::INFINITY, f32::min);
            let bottom = if bottom.is_finite() { bottom } else { 0.0 };
            let lift = (0.5 - bottom) * BLOCK_ITEM_SIZE;
            let sitting =
                Mat4::from_translation(base + Vec3::Y * lift) * Mat4::from_rotation_y(yaw);
            for offset in offsets.iter().take(copies) {
                let [x, y, z] = *offset;
                let m = sitting
                    * Mat4::from_translation(Vec3::new(x, y.abs(), z))
                    * Mat4::from_scale(Vec3::splat(BLOCK_ITEM_SIZE))
                    * Mat4::from_translation(Vec3::splat(-0.5));
                self.held_lit(m, held, lamp, 0.0);
            }
        }
    }

    pub fn ribbon(&mut self, a: Vec3, b: Vec3, half: f32, toward: Vec3, color: [f32; 4]) {
        let side = (b - a).cross(toward).normalize_or_zero() * half;
        let corners = [a - side, a + side, b + side, b - side];
        let uv = [[0.0; 2]; 4];
        self.quad(Layer::Model, corners, uv, color, [0.0, 0.0]);
        self.quad(
            Layer::Model,
            [corners[3], corners[2], corners[1], corners[0]],
            uv,
            color,
            [0.0, 0.0],
        );
    }

    pub fn guardian_beam(&mut self, from: Vec3, to: Vec3, progress: f32, time: f32) {
        let axis = to - from;
        let length = axis.length();
        if length < 1e-3 || !length.is_finite() {
            return;
        }
        let f = axis / length;
        let seed = if f.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
        let side = f.cross(seed).normalize_or_zero();
        let up = side.cross(f).normalize_or_zero();
        let strength = progress.clamp(0.0, 1.0);
        let heat = strength * strength;
        let color = [
            (64.0 + heat * 191.0) / 255.0,
            (32.0 + heat * 191.0) / 255.0,
            (128.0 - heat * 64.0) / 255.0,
            1.0,
        ];
        let origin = texture_origin(MobTexture::GuardianBeam);
        let spin = time * 0.05 * -1.5;
        let corner = |step: usize| {
            let angle =
                spin + std::f32::consts::FRAC_PI_4 + step as f32 * std::f32::consts::FRAC_PI_2;
            (side * angle.cos() + up * angle.sin()) * GUARDIAN_BEAM_RADIUS
        };
        let scroll = (time * 0.5).fract();
        let tiles = length * GUARDIAN_BEAM_TILES;
        let segments = tiles.ceil() as usize + 1;
        for index in 0..segments.min(GUARDIAN_BEAM_SEGMENTS) {
            let start = (index as f32 - scroll).max(0.0);
            let end = (index as f32 + 1.0 - scroll).min(tiles);
            if end <= start {
                continue;
            }
            let v0 = (start - (index as f32 - scroll)) * 32.0;
            let v1 = v0 + (end - start) * 32.0;
            let a = from + f * (start / GUARDIAN_BEAM_TILES);
            let b = from + f * (end / GUARDIAN_BEAM_TILES);
            for step in 0..4 {
                let (c0, c1) = (corner(step), corner(step + 1));
                let uv = [
                    sheet_uv(origin, 0.0, v0),
                    sheet_uv(origin, 32.0, v0),
                    sheet_uv(origin, 32.0, v1),
                    sheet_uv(origin, 0.0, v1),
                ];
                let corners = [a + c0, a + c1, b + c1, b + c0];
                self.quad(Layer::Model, corners, uv, color, [1.0, 0.0]);
                self.quad(
                    Layer::Model,
                    [corners[3], corners[2], corners[1], corners[0]],
                    [uv[3], uv[2], uv[1], uv[0]],
                    color,
                    [1.0, 0.0],
                );
            }
        }
    }

    pub fn sprite(
        &mut self,
        center: Vec3,
        held: &HeldItem<'_>,
        size: f32,
        basis: (Vec3, Vec3, Vec3),
        lamp: [f32; 3],
    ) {
        let (right, up, toward) = basis;
        let m = Mat4::from_cols(
            right.extend(0.0),
            up.extend(0.0),
            toward.extend(0.0),
            center.extend(1.0),
        ) * Mat4::from_scale(Vec3::splat(size))
            * Mat4::from_translation(Vec3::splat(-0.5));
        self.held_lit(m, held, lamp, 0.0);
    }

    pub fn fire(
        &mut self,
        base: Vec3,
        width: f32,
        height: f32,
        right: Vec3,
        toward_camera: Vec3,
        tick: u64,
    ) {
        let scale = width * FIRE_WIDTH;
        if scale <= 0.0 {
            return;
        }
        let toward = Vec3::new(toward_camera.x, 0.0, toward_camera.z).normalize_or_zero();
        let tall = height / scale;
        let near = FIRE_NEAR - FIRE_NEAR_STEP * tall.floor();
        let mut half = FIRE_HALF_WIDTH;
        let mut layer = 0;
        while (layer as f32) * FIRE_STEP < tall && layer < MAX_FIRE_LAYERS {
            let (texture, frame) = if layer % 2 == 0 {
                (MobTexture::FireLow, (tick + FIRE_FRAMES / 2) % FIRE_FRAMES)
            } else {
                (MobTexture::FireHigh, tick % FIRE_FRAMES)
            };
            let top = frame as f32 * FIRE_CELL;
            let (u0, u1) = if (layer / 2) % 2 == 0 {
                (0.0, FIRE_CELL)
            } else {
                (FIRE_CELL, 0.0)
            };
            let center = base
                + Vec3::Y * ((layer as f32 * FIRE_STEP + FIRE_HEIGHT / 2.0) * scale)
                + toward * ((near - FIRE_DEPTH_STEP * layer as f32) * scale);
            self.front_quad(
                center,
                right,
                Vec3::Y,
                (half * scale, FIRE_HEIGHT / 2.0 * scale),
                texture_origin(texture),
                [u0, top, u1, top + FIRE_CELL],
                [1.0; 4],
                [1.0, 0.0],
            );
            half *= FIRE_TAPER;
            layer += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StandInstance;
    use crate::entities::HeadItem;
    use crate::entities::{FrameContent, MapCard, MapCardIcon};
    use crate::object_draw::Gaze;
    use crate::player_model::ARMOUR_SLOTS;

    #[test]
    fn xp_icons_follow_the_value_steps() {
        assert_eq!(xp_icon(1), 0);
        assert_eq!(xp_icon(3), 1);
        assert_eq!(xp_icon(17), 3);
        assert_eq!(xp_icon(148), 5);
        assert_eq!(xp_icon(2477), 10);
        assert_eq!(xp_icon(32000), 10);
    }

    const GAZE: Gaze = Gaze {
        yaw: 0.0,
        pitch: 0.0,
    };

    fn unit_model(block: bool) -> mako_assets::HeldModel {
        let face = |z: f32| mako_assets::HeldQuad {
            atlas: None,
            corners: [[0.0, 1.0, z], [1.0, 1.0, z], [1.0, 0.0, z], [0.0, 0.0, z]],
            uv: [[0.0, 0.0]; 4],
            normal: [0.0, 0.0, 1.0],
            tint: mako_assets::TINT_NONE,
        };
        mako_assets::HeldModel {
            quads: if block {
                vec![face(0.0), face(1.0)]
            } else {
                vec![face(0.5), face(0.5)]
            },
            block,
            builtin: mako_assets::Builtin::None,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        }
    }

    fn extent(mesh: &EntityMesh) -> (Vec3, Vec3) {
        mesh.positions().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(low, high), p| (low.min(p), high.max(p)),
        )
    }

    fn drawn(model: &mako_assets::HeldModel, spin: f32, bob: f32, count: u8) -> EntityMesh {
        let held = HeldItem {
            model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut mesh = EntityMesh::default();
        mesh.item_entity(Vec3::ZERO, spin, bob, count, &held, [1.0; 3]);
        mesh
    }

    fn resting(model: &mako_assets::HeldModel, count: u8) -> EntityMesh {
        let held = HeldItem {
            model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut mesh = EntityMesh::default();
        mesh.item_entity_resting(Vec3::ZERO, 0.7, count, &held, [1.0; 3]);
        mesh
    }

    #[test]
    fn a_resting_flat_item_lies_on_the_ground() {
        for count in [1, 64] {
            let (low, high) = extent(&resting(&unit_model(false), count));
            assert!(low.y >= 0.0 && low.y < 0.05, "{count}: {low}");
            assert!(high.y - low.y < 0.2, "{count}: {low} {high}");
            assert!(high.x - low.x > 0.4, "{count}: {low} {high}");
        }
    }

    #[test]
    fn a_resting_block_sits_on_the_ground() {
        for count in [1, 64] {
            let (low, _) = extent(&resting(&unit_model(true), count));
            assert!(low.y.abs() < 1e-4, "{count}: {low}");
        }
    }

    #[test]
    fn a_resting_block_model_lands_on_its_lowest_point() {
        for shift in [0.5, -0.875] {
            let mut model = unit_model(true);
            for quad in &mut model.quads {
                for corner in &mut quad.corners {
                    corner[1] += shift;
                }
            }
            let (low, _) = extent(&resting(&model, 1));
            assert!(low.y.abs() < 1e-4, "{shift}: {low}");
        }
    }

    #[test]
    fn a_facing_item_is_a_half_block_sprite_above_the_ground() {
        let model = unit_model(false);
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut mesh = EntityMesh::default();
        mesh.item_entity_facing(
            Vec3::ZERO,
            0.1,
            &held,
            (Vec3::X, Vec3::Y, Vec3::Z),
            [1.0; 3],
        );
        let (low, high) = extent(&mesh);
        assert!((high.x - low.x - 0.5).abs() < 1e-5);
        assert!((high.y - low.y - 0.5).abs() < 1e-5);
        assert!(low.y > 0.0);
    }

    #[test]
    fn a_dropped_block_is_a_quarter_wide_and_a_flat_item_half_wide() {
        let (low, high) = extent(&drawn(&unit_model(true), 0.0, 0.0, 1));
        assert!((high.x - low.x - 0.25).abs() < 1e-5);
        assert!((high.y - low.y - 0.25).abs() < 1e-5);
        let (low, high) = extent(&drawn(&unit_model(false), 0.0, 0.0, 1));
        assert!((high.x - low.x - 0.5).abs() < 1e-5);
        assert!((high.y - low.y - 0.5).abs() < 1e-5);
    }

    #[test]
    fn the_bob_lifts_the_item_and_the_spin_turns_it() {
        let flat = unit_model(false);
        let (low, _) = extent(&drawn(&flat, 0.0, 0.0, 1));
        let (raised, _) = extent(&drawn(&flat, 0.0, 0.2, 1));
        assert!(low.y.abs() < 1e-5);
        assert!((raised.y - 0.2).abs() < 1e-5);
        let (_, facing) = extent(&drawn(&flat, 0.0, 0.0, 1));
        let (_, turned) = extent(&drawn(&flat, std::f32::consts::FRAC_PI_2, 0.0, 1));
        assert!(facing.x > 0.2 && turned.x < 0.01);
        assert!(turned.z > 0.2 && facing.z < 0.01);
    }

    #[test]
    fn a_full_flat_stack_is_layered_and_a_full_block_stack_scatters() {
        let flat = drawn(&unit_model(false), 0.0, 0.0, 64);
        assert_eq!(flat.quad_count(), 10);
        let (low, high) = extent(&flat);
        assert!(
            (high.z - low.z - 4.0 * 0.046875).abs() < 1e-5,
            "{}",
            high.z - low.z
        );
        let block = drawn(&unit_model(true), 0.0, 0.0, 64);
        let (low, high) = extent(&block);
        assert!(high.x - low.x > 0.25);
    }

    #[test]
    fn the_orb_keeps_one_size_for_every_value() {
        let draw = |count: i16, age: f32| {
            let mut mesh = EntityMesh::default();
            mesh.xp_orb(Vec3::ZERO, count, age, GAZE, [1.0; 3]);
            mesh
        };
        let (low, high) = extent(&draw(1, 0.0));
        let (big_low, big_high) = extent(&draw(2477, 0.0));
        assert!((high.x - low.x - 0.3).abs() < 1e-5);
        assert_eq!(high - low, big_high - big_low);
        assert_eq!(draw(1, 0.0).quad_count(), 1);
    }

    #[test]
    fn tnt_swells_late_and_flashes_every_other_five_ticks() {
        assert_eq!(tnt_swell(10.0), 1.0);
        assert!(tnt_swell(0.0) > 1.25);
        assert_eq!([80.0, 9.0, 4.0].map(tnt_flash), [1.0, 0.0, 1.0]);
    }

    #[test]
    fn painting_table_has_every_title() {
        assert_eq!(PAINTING_ART.len(), mako_world::PAINTING_TITLES.len());
        for art in PAINTING_ART {
            assert!(art.width % 16 == 0 && art.height % 16 == 0);
            assert!(art.x + art.width <= 256 && art.y + art.height <= 256);
        }
        assert_eq!(PAINTING_ART[25].width, 64);
        assert_eq!(PAINTING_ART[25].height, 48);
    }

    #[test]
    fn wide_paintings_shift_along_the_wall_and_sit_behind_the_block_centre() {
        let kebab = painting_center(Vec3::ZERO, &PAINTING_ART[0], 0);
        assert!((kebab - Vec3::new(0.5, 0.5, 0.03125)).length() < 1e-5);
        let pool = painting_center(Vec3::ZERO, &PAINTING_ART[7], 0);
        assert!((pool.x - 1.0).abs() < 1e-5);
        let big = painting_center(Vec3::ZERO, &PAINTING_ART[21], 2);
        assert!((big.y - 1.0).abs() < 1e-5);
        assert!((big.x - 0.0).abs() < 1e-5);
    }

    #[test]
    fn wobble_decays_with_the_hit_timer_and_follows_the_direction() {
        assert_eq!(wobble_degrees(0.0, 40.0, 1), 0.0);
        let swing = wobble_degrees(5.0, 20.0, 1);
        assert!((swing - 5.0f32.sin() * 5.0 * 2.0).abs() < 1e-5);
        assert_eq!(wobble_degrees(5.0, 20.0, -1), -swing);
        assert_eq!(wobble_degrees(5.0, -3.0, 1), 0.0);
    }

    #[test]
    fn a_fishing_line_has_two_sides() {
        let a = Vec3::new(0.0, 2.0, 0.0);
        let b = Vec3::new(6.0, 2.0, 0.0);
        let mut line = EntityMesh::default();
        line.fishing_line(a, b, Vec3::ZERO, 0.001);
        assert_eq!(line.quad_count(), 32);
    }

    #[test]
    fn projectiles_and_knots_draw_quads() {
        let lamp = [1.0; 3];
        let mut mesh = EntityMesh::default();
        mesh.arrow(Vec3::ZERO, 90.0, 20.0, 3.0, lamp);
        assert_eq!(mesh.quad_count(), 6);
        mesh.leash_knot(Vec3::ZERO, lamp);
        mesh.wither_skull(Vec3::ZERO, 0.0, 0.0, true, lamp);
        mesh.bobber(Vec3::ZERO, GAZE, lamp);
        assert_eq!(mesh.quad_count(), 6 + 6 + 6 + 1);
    }

    #[test]
    fn facings_are_unit_horizontal_vectors() {
        for d in 0..4 {
            assert!((facing(d).length() - 1.0).abs() < 1e-6);
            assert_eq!(facing(d).y, 0.0);
        }
        assert_eq!(facing(4), facing(0));
    }

    #[test]
    fn a_framed_map_covers_exactly_the_block_face() {
        let card = MapCard {
            slot: 0,
            icons: &[],
        };
        let mut mesh = EntityMesh::default();
        let content = FrameContent::Map(Some(&card));
        mesh.item_frame(Vec3::ZERO, 2, None, content, 0, [1.0; 3]);
        let (low, high) = extent(&mesh);
        assert!((low - Vec3::new(0.0, 0.0, 0.92)).length() < 0.02, "{low}");
        assert!((high - Vec3::new(1.0, 1.0, 0.94)).length() < 0.02, "{high}");
    }

    #[test]
    fn framed_maps_show_only_frame_markers() {
        let icon = |kind| MapCardIcon {
            kind,
            rotation: 0,
            x: 0,
            z: 0,
        };
        let icons = [icon(0), icon(1), icon(6), icon(7)];
        let quads = |icons| {
            let card = MapCard { slot: 0, icons };
            let mut mesh = EntityMesh::default();
            let content = FrameContent::Map(Some(&card));
            mesh.item_frame(Vec3::ZERO, 2, None, content, 0, [1.0; 3]);
            mesh.quad_count()
        };
        assert_eq!(quads(&icons), quads(&[]) + 1);
        let mut held = EntityMesh::default();
        held.map_card(
            Mat4::IDENTITY,
            &MapCard {
                slot: 0,
                icons: &icons,
            },
            [1.0; 3],
        );
        let mut bare = EntityMesh::default();
        bare.map_card(
            Mat4::IDENTITY,
            &MapCard {
                slot: 0,
                icons: &[],
            },
            [1.0; 3],
        );
        assert_eq!(held.quad_count(), bare.quad_count() + 4);
    }

    #[test]
    fn paintings_frames_orbs_and_carts_draw_quads() {
        let lamp = [1.0; 3];
        let mut mesh = EntityMesh::default();
        mesh.painting(Vec3::new(1.0, 2.0, 3.0), 7, 1, |_| lamp);
        assert_eq!(mesh.quad_count(), 2 * 6);
        mesh.painting(Vec3::ZERO, 99, 0, |_| lamp);
        assert_eq!(mesh.quad_count(), 2 * 6);
        let mut mesh = EntityMesh::default();
        mesh.guardian_beam(Vec3::ZERO, Vec3::new(0.0, 0.0, 3.0), 0.5, 7.0);
        assert!(mesh.quad_count() >= 8);
        let mut empty = EntityMesh::default();
        empty.guardian_beam(Vec3::ONE, Vec3::ONE, 0.5, 7.0);
        assert_eq!(empty.quad_count(), 0);
        let mut mesh = EntityMesh::default();
        mesh.xp_orb(Vec3::ZERO, 5, 3.0, GAZE, lamp);
        assert_eq!(mesh.quad_count(), 1);
        let mut mesh = EntityMesh::default();
        mesh.boat(Vec3::ZERO, 30.0, 4.0, lamp);
        mesh.minecart(1, Vec3::ZERO, CartTilt::default(), None, (lamp, 1.0));
        assert!(mesh.quad_count() == 66);
    }

    #[test]
    fn armor_stand_hides_arms_and_base_when_flags_say_so() {
        let stand = |arms, base| StandInstance {
            position: Vec3::ZERO,
            yaw: 0.0,
            pose: mako_world::STAND_DEFAULT_POSE,
            small: false,
            arms,
            base,
            visible: true,
            armour: [None; ARMOUR_SLOTS],
            hurt: false,
            age: 0.0,
        };
        let mut full = EntityMesh::default();
        full.armor_stand(&stand(true, true), None, None, [1.0; 3]);
        let mut bare = EntityMesh::default();
        bare.armor_stand(&stand(false, false), None, None, [1.0; 3]);
        assert_eq!(full.quad_count() - bare.quad_count(), 18);
    }

    #[test]
    fn invisible_armor_stand_draws_no_body_parts() {
        let mut stand = StandInstance {
            position: Vec3::ZERO,
            yaw: 0.0,
            pose: mako_world::STAND_DEFAULT_POSE,
            small: false,
            arms: true,
            base: true,
            visible: false,
            armour: [None; ARMOUR_SLOTS],
            hurt: false,
            age: 0.0,
        };
        let mut mesh = EntityMesh::default();
        mesh.armor_stand(&stand, None, None, [1.0; 3]);
        assert_eq!(mesh.quad_count(), 0);
        stand.visible = true;
        mesh.armor_stand(&stand, None, None, [1.0; 3]);
        assert!(mesh.quad_count() > 0);
    }

    #[test]
    fn an_armor_stand_draws_a_head_item_even_when_invisible() {
        let stand = StandInstance {
            position: Vec3::ZERO,
            yaw: 0.0,
            pose: mako_world::STAND_DEFAULT_POSE,
            small: false,
            arms: true,
            base: true,
            visible: false,
            armour: [None; ARMOUR_SLOTS],
            hurt: false,
            age: 0.0,
        };
        let model = unit_model(true);
        let crown = HeadItem {
            held: HeldItem {
                model: &model,
                enchanted: false,
                uv_shift: [0.0; 2],
                skull_skin: None,
                tints: [[1.0; 4]; 5],
            },
            skull: true,
        };
        let mut mesh = EntityMesh::default();
        mesh.armor_stand(&stand, None, Some(&crown), [1.0; 3]);
        assert_eq!(mesh.quad_count(), 2);
    }

    #[test]
    fn fire_stacks_the_layers_measured_on_the_real_client() {
        let layers = |width: f32, height: f32| {
            let mut mesh = EntityMesh::default();
            mesh.fire(Vec3::ZERO, width, height, Vec3::X, Vec3::Z, 0);
            let quads: Vec<Vec<Vec3>> = mesh
                .positions()
                .collect::<Vec<_>>()
                .chunks(4)
                .map(<[Vec3]>::to_vec)
                .collect();
            quads
        };
        assert_eq!(layers(0.9, 0.9).len(), 2);
        assert_eq!(layers(0.4, 0.7).len(), 3);
        let zombie = layers(0.6, 1.8);
        assert_eq!(zombie.len(), 5);
        let scale = 0.84f32;
        for (i, quad) in zombie.iter().enumerate() {
            let low = quad.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            let high = quad.iter().map(|p| p.y).fold(f32::MIN, f32::max);
            let wide = quad.iter().map(|p| p.x.abs()).fold(0.0, f32::max);
            let step = i as f32;
            assert!((low - 0.45 * step * scale).abs() < 1e-4);
            assert!((high - low - 1.4 * scale).abs() < 1e-4);
            assert!((wide - 0.5 * 0.9f32.powi(i as i32) * scale).abs() < 1e-4);
            assert!((quad[0].z - (0.26 - 0.03 * step) * scale).abs() < 1e-4);
        }
        assert!(layers(0.0, 1.0).is_empty());
    }
}
