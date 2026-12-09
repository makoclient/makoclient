use std::f32::consts::{FRAC_PI_2, FRAC_PI_8, PI};

use glam::{Mat4, Vec3};
use mako_assets::{Image, VersionJar};

use crate::mob_parts::{Cube, MAX_PARTS, NO_PARENT, c};
use crate::player_model::{Joint, MODEL_LIFT, PIXEL, PartKind, SkinBox, box_faces};

const HALF_PI: f32 = FRAC_PI_2;
const LIMB_FREQUENCY: f32 = 0.6662;
const LEG_SWING: f32 = 1.4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PartAnim {
    Static,
    Look,
    Limb { phase: f32, gain: f32, clamp: f32 },
    Arm { phase: f32 },
    RaisedArm { side: f32 },
    SpiderLeg { index: u8 },
    Wing { side: f32 },
    GolemLeg { side: f32 },
    GolemArm { side: f32 },
    Tail,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobPart {
    pub name: &'static str,
    pub cubes: &'static [Cube],
    pub pivot: [f32; 3],
    pub angles: [f32; 3],
    pub parent: u8,
    pub overlay: bool,
    pub anim: PartAnim,
}

const fn part(name: &'static str, cubes: &'static [Cube], pivot: [f32; 3]) -> MobPart {
    MobPart {
        name,
        cubes,
        pivot,
        angles: [0.0; 3],
        parent: NO_PARENT,
        overlay: false,
        anim: PartAnim::Static,
    }
}

impl MobPart {
    pub const fn rot(mut self, x: f32, y: f32, z: f32) -> Self {
        self.angles = [x, y, z];
        self
    }

    pub const fn of(mut self, parent: u8) -> Self {
        self.parent = parent;
        self
    }

    pub const fn over(mut self) -> Self {
        self.overlay = true;
        self
    }

    pub const fn anim(mut self, anim: PartAnim) -> Self {
        self.anim = anim;
        self
    }

    pub const fn look(mut self) -> Self {
        self.anim = PartAnim::Look;
        self
    }

    pub const fn limb(mut self, phase: f32, gain: f32) -> Self {
        self.anim = PartAnim::Limb {
            phase,
            gain,
            clamp: 0.0,
        };
        self
    }

    pub const fn clamped_limb(mut self, phase: f32, gain: f32, clamp: f32) -> Self {
        self.anim = PartAnim::Limb { phase, gain, clamp };
        self
    }

    pub const fn arm(mut self, phase: f32) -> Self {
        self.anim = PartAnim::Arm { phase };
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobModel {
    pub name: &'static str,
    pub texture: &'static str,
    pub tex_size: [u32; 2],
    pub overlay_texture: Option<&'static str>,
    pub scale: f32,
    pub parts: &'static [MobPart],
}

const fn model(
    name: &'static str,
    texture: &'static str,
    tex_size: [u32; 2],
    scale: f32,
    parts: &'static [MobPart],
) -> MobModel {
    MobModel {
        name,
        texture,
        tex_size,
        overlay_texture: None,
        scale,
        parts,
    }
}

const BIPED_HEAD: u8 = 0;

const BIPED_ARM_R: [Cube; 1] = [c([40.0, 16.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0])];
const BIPED_ARM_L: [Cube; 1] = [c([40.0, 16.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]).flip()];
const BIPED_LEG_R: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])];
const BIPED_LEG_L: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).flip()];

const ZOMBIE_HEAD: [Cube; 1] = [c([0.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0])];
const ZOMBIE_BODY: Cube = c([16.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]);

static ZOMBIE_PARTS: [MobPart; 6] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &BIPED_ARM_R, [-5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: 1.0 }),
    part("left_arm", &BIPED_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: -1.0 }),
    part("right_leg", &BIPED_LEG_R, [-1.9, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &BIPED_LEG_L, [1.9, 12.0, 0.0]).limb(PI, LEG_SWING),
];

const SKELETON_ARM: [Cube; 1] = [c([40.0, 16.0], [-1.0, -2.0, -1.0], [2.0, 12.0, 2.0])];
const SKELETON_ARM_L: [Cube; 1] = [c([40.0, 16.0], [-1.0, -2.0, -1.0], [2.0, 12.0, 2.0]).flip()];
const SKELETON_LEG: [Cube; 1] = [c([0.0, 16.0], [-1.0, 0.0, -1.0], [2.0, 12.0, 2.0])];
const SKELETON_LEG_L: [Cube; 1] = [c([0.0, 16.0], [-1.0, 0.0, -1.0], [2.0, 12.0, 2.0]).flip()];

static SKELETON_PARTS: [MobPart; 6] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &SKELETON_ARM, [-5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: 1.0 }),
    part("left_arm", &SKELETON_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: -1.0 }),
    part("right_leg", &SKELETON_LEG, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &SKELETON_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING),
];

const CREEPER_LEG: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 6.0, 4.0])];

static CREEPER_PARTS: [MobPart; 6] = [
    part("head", &ZOMBIE_HEAD, [0.0, 6.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 6.0, 0.0]),
    part("leg_back_right", &CREEPER_LEG, [-2.0, 18.0, 4.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &CREEPER_LEG, [2.0, 18.0, 4.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &CREEPER_LEG, [-2.0, 18.0, -4.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &CREEPER_LEG, [2.0, 18.0, -4.0]).limb(0.0, LEG_SWING),
];

const SPIDER_NECK: [Cube; 1] = [c([0.0, 0.0], [-3.0, -3.0, -3.0], [6.0, 6.0, 6.0])];
const SPIDER_HEAD: [Cube; 1] = [c([32.0, 4.0], [-4.0, -4.0, -8.0], [8.0, 8.0, 8.0])];
const SPIDER_BODY: [Cube; 1] = [c([0.0, 12.0], [-5.0, -4.0, -6.0], [10.0, 8.0, 12.0])];
const SPIDER_LEG_RIGHT: [Cube; 1] = [c([18.0, 0.0], [-15.0, -1.0, -1.0], [16.0, 2.0, 2.0])];
const SPIDER_LEG_LEFT: [Cube; 1] = [c([18.0, 0.0], [-1.0, -1.0, -1.0], [16.0, 2.0, 2.0])];

static SPIDER_PARTS: [MobPart; 11] = [
    part("head", &SPIDER_HEAD, [0.0, 15.0, -3.0]).look(),
    part("neck", &SPIDER_NECK, [0.0, 15.0, 0.0]),
    part("body", &SPIDER_BODY, [0.0, 15.0, 9.0]),
    part("leg_right_0", &SPIDER_LEG_RIGHT, [-4.0, 15.0, 2.0])
        .anim(PartAnim::SpiderLeg { index: 0 }),
    part("leg_left_0", &SPIDER_LEG_LEFT, [4.0, 15.0, 2.0]).anim(PartAnim::SpiderLeg { index: 1 }),
    part("leg_right_1", &SPIDER_LEG_RIGHT, [-4.0, 15.0, 1.0])
        .anim(PartAnim::SpiderLeg { index: 2 }),
    part("leg_left_1", &SPIDER_LEG_LEFT, [4.0, 15.0, 1.0]).anim(PartAnim::SpiderLeg { index: 3 }),
    part("leg_right_2", &SPIDER_LEG_RIGHT, [-4.0, 15.0, 0.0])
        .anim(PartAnim::SpiderLeg { index: 4 }),
    part("leg_left_2", &SPIDER_LEG_LEFT, [4.0, 15.0, 0.0]).anim(PartAnim::SpiderLeg { index: 5 }),
    part("leg_right_3", &SPIDER_LEG_RIGHT, [-4.0, 15.0, -1.0])
        .anim(PartAnim::SpiderLeg { index: 6 }),
    part("leg_left_3", &SPIDER_LEG_LEFT, [4.0, 15.0, -1.0]).anim(PartAnim::SpiderLeg { index: 7 }),
];

const ENDERMAN_BODY: [Cube; 1] = [c([32.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0])];
const ENDERMAN_LIMB: [Cube; 1] = [c([56.0, 0.0], [-1.0, -2.0, -1.0], [2.0, 30.0, 2.0])];
const ENDERMAN_LIMB_L: [Cube; 1] = [c([56.0, 0.0], [-1.0, -2.0, -1.0], [2.0, 30.0, 2.0]).flip()];
const ENDERMAN_LEG: [Cube; 1] = [c([56.0, 0.0], [-1.0, 0.0, -1.0], [2.0, 30.0, 2.0])];
const ENDERMAN_LEG_L: [Cube; 1] = [c([56.0, 0.0], [-1.0, 0.0, -1.0], [2.0, 30.0, 2.0]).flip()];

static ENDERMAN_PARTS: [MobPart; 6] = [
    part("head", &ZOMBIE_HEAD, [0.0, -14.0, 0.0]).look(),
    part("body", &ENDERMAN_BODY, [0.0, -14.0, 0.0]),
    part("right_arm", &ENDERMAN_LIMB, [-5.0, -12.0, 0.0]).clamped_limb(PI, 0.5, 0.4),
    part("left_arm", &ENDERMAN_LIMB_L, [5.0, -12.0, 0.0]).clamped_limb(0.0, 0.5, 0.4),
    part("right_leg", &ENDERMAN_LEG, [-2.0, -6.0, 0.0]).clamped_limb(0.0, LEG_SWING * 0.5, 0.4),
    part("left_leg", &ENDERMAN_LEG_L, [2.0, -6.0, 0.0]).clamped_limb(PI, LEG_SWING * 0.5, 0.4),
];

const QUAD_LEG_SHORT: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 6.0, 4.0])];
const QUAD_LEG_LONG: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])];

const PIG_HEAD: [Cube; 2] = [
    c([0.0, 0.0], [-4.0, -4.0, -8.0], [8.0, 8.0, 8.0]),
    c([16.0, 16.0], [-2.0, 0.0, -9.0], [4.0, 3.0, 1.0]),
];
const PIG_BODY: [Cube; 1] = [c([28.0, 8.0], [-5.0, -10.0, -7.0], [10.0, 16.0, 8.0])];

static PIG_PARTS: [MobPart; 6] = [
    part("head", &PIG_HEAD, [0.0, 12.0, -6.0]).look(),
    part("body", &PIG_BODY, [0.0, 11.0, 2.0]).rot(HALF_PI, 0.0, 0.0),
    part("leg_back_right", &QUAD_LEG_SHORT, [-3.0, 18.0, 7.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &QUAD_LEG_SHORT, [3.0, 18.0, 7.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &QUAD_LEG_SHORT, [-3.0, 18.0, -5.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &QUAD_LEG_SHORT, [3.0, 18.0, -5.0]).limb(0.0, LEG_SWING),
];

const COW_HEAD: [Cube; 4] = [
    c([0.0, 0.0], [-4.0, -4.0, -6.0], [8.0, 8.0, 6.0]),
    c([22.0, 0.0], [-5.0, -5.0, -4.0], [1.0, 3.0, 1.0]),
    c([22.0, 0.0], [4.0, -5.0, -4.0], [1.0, 3.0, 1.0]),
    c([0.0, 32.0], [-3.0, -1.0, -7.0], [6.0, 3.0, 1.0]),
];
const COW_BODY: [Cube; 2] = [
    c([18.0, 4.0], [-6.0, -10.0, -7.0], [12.0, 18.0, 10.0]),
    c([52.0, 0.0], [-2.0, 2.0, -8.0], [4.0, 6.0, 1.0]),
];

static COW_PARTS: [MobPart; 6] = [
    part("head", &COW_HEAD, [0.0, 4.0, -8.0]).look(),
    part("body", &COW_BODY, [0.0, 5.0, 2.0]).rot(HALF_PI, 0.0, 0.0),
    part("leg_back_right", &QUAD_LEG_LONG, [-4.0, 12.0, 7.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &QUAD_LEG_LONG, [4.0, 12.0, 7.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &QUAD_LEG_LONG, [-4.0, 12.0, -6.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &QUAD_LEG_LONG, [4.0, 12.0, -6.0]).limb(0.0, LEG_SWING),
];

const SHEEP_HEAD: [Cube; 1] = [c([0.0, 0.0], [-3.0, -4.0, -6.0], [6.0, 6.0, 8.0])];
const SHEEP_BODY: [Cube; 1] = [c([28.0, 8.0], [-4.0, -10.0, -7.0], [8.0, 16.0, 6.0])];
const SHEEP_WOOL_HEAD: [Cube; 1] = [c([0.0, 0.0], [-3.0, -4.0, -4.0], [6.0, 6.0, 6.0]).grow(0.6)];
const SHEEP_WOOL_BODY: [Cube; 1] =
    [c([28.0, 8.0], [-4.0, -10.0, -7.0], [8.0, 16.0, 6.0]).grow(1.75)];
const SHEEP_WOOL_LEG: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 6.0, 4.0]).grow(0.5)];

static SHEEP_PARTS: [MobPart; 12] = [
    part("head", &SHEEP_HEAD, [0.0, 6.0, -8.0]).look(),
    part("body", &SHEEP_BODY, [0.0, 5.0, 2.0]).rot(HALF_PI, 0.0, 0.0),
    part("leg_back_right", &QUAD_LEG_LONG, [-3.0, 12.0, 7.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &QUAD_LEG_LONG, [3.0, 12.0, 7.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &QUAD_LEG_LONG, [-3.0, 12.0, -5.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &QUAD_LEG_LONG, [3.0, 12.0, -5.0]).limb(0.0, LEG_SWING),
    part("wool_head", &SHEEP_WOOL_HEAD, [0.0, 6.0, -8.0])
        .look()
        .over(),
    part("wool_body", &SHEEP_WOOL_BODY, [0.0, 5.0, 2.0])
        .rot(HALF_PI, 0.0, 0.0)
        .over(),
    part("wool_leg_back_right", &SHEEP_WOOL_LEG, [-3.0, 12.0, 7.0])
        .limb(0.0, LEG_SWING)
        .over(),
    part("wool_leg_back_left", &SHEEP_WOOL_LEG, [3.0, 12.0, 7.0])
        .limb(PI, LEG_SWING)
        .over(),
    part("wool_leg_front_right", &SHEEP_WOOL_LEG, [-3.0, 12.0, -5.0])
        .limb(PI, LEG_SWING)
        .over(),
    part("wool_leg_front_left", &SHEEP_WOOL_LEG, [3.0, 12.0, -5.0])
        .limb(0.0, LEG_SWING)
        .over(),
];

const CHICKEN_HEAD: [Cube; 1] = [c([0.0, 0.0], [-2.0, -6.0, -2.0], [4.0, 6.0, 3.0])];
const CHICKEN_BEAK: [Cube; 1] = [c([14.0, 0.0], [-2.0, -4.0, -4.0], [4.0, 2.0, 2.0])];
const CHICKEN_WATTLE: [Cube; 1] = [c([14.0, 4.0], [-1.0, -2.0, -3.0], [2.0, 2.0, 2.0])];
const CHICKEN_BODY: [Cube; 1] = [c([0.0, 9.0], [-3.0, -4.0, -3.0], [6.0, 8.0, 6.0])];
const CHICKEN_LEG: [Cube; 1] = [c([26.0, 0.0], [-1.0, 0.0, -3.0], [3.0, 5.0, 3.0])];
const CHICKEN_WING_R: [Cube; 1] = [c([24.0, 13.0], [0.0, 0.0, -3.0], [1.0, 4.0, 6.0])];
const CHICKEN_WING_L: [Cube; 1] = [c([24.0, 13.0], [-1.0, 0.0, -3.0], [1.0, 4.0, 6.0])];

static CHICKEN_PARTS: [MobPart; 8] = [
    part("head", &CHICKEN_HEAD, [0.0, 15.0, -4.0]).look(),
    part("beak", &CHICKEN_BEAK, [0.0, 15.0, -4.0]).look(),
    part("wattle", &CHICKEN_WATTLE, [0.0, 15.0, -4.0]).look(),
    part("body", &CHICKEN_BODY, [0.0, 16.0, 0.0]).rot(HALF_PI, 0.0, 0.0),
    part("right_leg", &CHICKEN_LEG, [-2.0, 19.0, 1.0]).limb(0.0, LEG_SWING),
    part("left_leg", &CHICKEN_LEG, [1.0, 19.0, 1.0]).limb(PI, LEG_SWING),
    part("right_wing", &CHICKEN_WING_R, [-4.0, 13.0, 0.0]).anim(PartAnim::Wing { side: 1.0 }),
    part("left_wing", &CHICKEN_WING_L, [4.0, 13.0, 0.0]).anim(PartAnim::Wing { side: -1.0 }),
];

const VILLAGER_HEAD: [Cube; 1] = [c([0.0, 0.0], [-4.0, -10.0, -4.0], [8.0, 10.0, 8.0])];
const VILLAGER_NOSE: [Cube; 1] = [c([24.0, 0.0], [-1.0, -1.0, -6.0], [2.0, 4.0, 2.0])];
const VILLAGER_BODY: [Cube; 2] = [
    c([16.0, 20.0], [-4.0, 0.0, -3.0], [8.0, 12.0, 6.0]),
    c([0.0, 38.0], [-4.0, 0.0, -3.0], [8.0, 18.0, 6.0]).grow(0.5),
];
const VILLAGER_ARMS: [Cube; 3] = [
    c([44.0, 22.0], [-8.0, -2.0, -2.0], [4.0, 8.0, 4.0]),
    c([44.0, 22.0], [4.0, -2.0, -2.0], [4.0, 8.0, 4.0]).flip(),
    c([40.0, 38.0], [-4.0, 2.0, -2.0], [8.0, 4.0, 4.0]),
];
const VILLAGER_LEG_R: [Cube; 1] = [c([0.0, 22.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])];
const VILLAGER_LEG_L: [Cube; 1] = [c([0.0, 22.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).flip()];

static VILLAGER_PARTS: [MobPart; 6] = [
    part("head", &VILLAGER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("nose", &VILLAGER_NOSE, [0.0, -2.0, 0.0]).of(BIPED_HEAD),
    part("body", &VILLAGER_BODY, [0.0, 0.0, 0.0]),
    part("arms", &VILLAGER_ARMS, [0.0, 3.0, -1.0]).rot(-0.75, 0.0, 0.0),
    part("right_leg", &VILLAGER_LEG_R, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING * 0.5),
    part("left_leg", &VILLAGER_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING * 0.5),
];

const WITCH_BRIM: [Cube; 1] = [c([0.0, 64.0], [0.0, 0.0, 0.0], [10.0, 2.0, 10.0])];
const WITCH_HAT_LOW: [Cube; 1] = [c([0.0, 76.0], [0.0, 0.0, 0.0], [7.0, 4.0, 7.0])];
const WITCH_HAT_HIGH: [Cube; 1] = [c([0.0, 87.0], [0.0, 0.0, 0.0], [4.0, 4.0, 4.0])];
const WITCH_HAT_TIP: [Cube; 1] = [c([0.0, 95.0], [0.0, 0.0, 0.0], [1.0, 2.0, 1.0]).grow(0.25)];
const WITCH_MOLE: Cube = c([0.0, 0.0], [0.0, -3.0, -6.5], [1.0, 1.0, 1.0]).grow(0.25);
const WITCH_NOSE: [Cube; 2] = [
    c([24.0, 0.0], [-1.0, -1.0, -6.0], [2.0, 4.0, 2.0]),
    WITCH_MOLE,
];

static WITCH_PARTS: [MobPart; 10] = [
    part("head", &VILLAGER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("nose", &WITCH_NOSE, [0.0, -2.0, 0.0]).of(BIPED_HEAD),
    part("body", &VILLAGER_BODY, [0.0, 0.0, 0.0]),
    part("arms", &VILLAGER_ARMS, [0.0, 3.0, -1.0]).rot(-0.75, 0.0, 0.0),
    part("right_leg", &VILLAGER_LEG_R, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING * 0.5),
    part("left_leg", &VILLAGER_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING * 0.5),
    part("hat_brim", &WITCH_BRIM, [-5.0, -10.03125, -5.0]).of(BIPED_HEAD),
    part("hat_low", &WITCH_HAT_LOW, [1.75, -4.0, 2.0])
        .rot(-0.05235988, 0.0, 0.02617994)
        .of(6),
    part("hat_high", &WITCH_HAT_HIGH, [1.75, -4.0, 2.0])
        .rot(-0.10471976, 0.0, 0.05235988)
        .of(7),
    part("hat_tip", &WITCH_HAT_TIP, [1.75, -2.0, 2.0])
        .rot(-0.20943952, 0.0, 0.10471976)
        .of(8),
];

const WOLF_HEAD: [Cube; 4] = [
    c([0.0, 0.0], [-3.0, -3.0, -3.0], [6.0, 6.0, 4.0]),
    c([16.0, 14.0], [-3.0, -5.0, 0.0], [2.0, 2.0, 1.0]),
    c([16.0, 14.0], [1.0, -5.0, 0.0], [2.0, 2.0, 1.0]),
    c([0.0, 10.0], [-1.5, 0.0, -3.0], [3.0, 3.0, 4.0]),
];
const WOLF_BODY: [Cube; 1] = [c([18.0, 14.0], [-4.0, -2.0, -3.0], [6.0, 9.0, 6.0])];
const WOLF_MANE: [Cube; 1] = [c([21.0, 0.0], [-4.0, -3.0, -3.0], [8.0, 6.0, 7.0])];
const WOLF_LEG: [Cube; 1] = [c([0.0, 18.0], [-1.0, 0.0, -1.0], [2.0, 8.0, 2.0])];
const WOLF_TAIL: [Cube; 1] = [c([9.0, 18.0], [-1.0, 0.0, -1.0], [2.0, 8.0, 2.0])];

static WOLF_PARTS: [MobPart; 8] = [
    part("head", &WOLF_HEAD, [-1.0, 13.5, -7.0]).look(),
    part("body", &WOLF_BODY, [0.0, 14.0, 2.0]).rot(HALF_PI, 0.0, 0.0),
    part("mane", &WOLF_MANE, [-1.0, 14.0, -3.0]).rot(HALF_PI, 0.0, 0.0),
    part("leg_back_right", &WOLF_LEG, [-2.5, 16.0, 7.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &WOLF_LEG, [0.5, 16.0, 7.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &WOLF_LEG, [-2.5, 16.0, -4.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &WOLF_LEG, [0.5, 16.0, -4.0]).limb(0.0, LEG_SWING),
    part("tail", &WOLF_TAIL, [-1.0, 12.0, 8.0]).anim(PartAnim::Tail),
];

const GOLEM_HEAD: [Cube; 2] = [
    c([0.0, 0.0], [-4.0, -12.0, -5.5], [8.0, 10.0, 8.0]),
    c([24.0, 0.0], [-1.0, -5.0, -7.5], [2.0, 4.0, 2.0]),
];
const GOLEM_BODY: [Cube; 1] = [c([0.0, 40.0], [-9.0, -2.0, -6.0], [18.0, 12.0, 11.0])];
const GOLEM_WAIST: [Cube; 1] = [c([0.0, 70.0], [-4.5, 10.0, -3.0], [9.0, 5.0, 6.0]).grow(0.5)];
const GOLEM_ARM_R: [Cube; 1] = [c([60.0, 21.0], [-13.0, -2.5, -3.0], [4.0, 30.0, 6.0])];
const GOLEM_ARM_L: [Cube; 1] = [c([60.0, 58.0], [9.0, -2.5, -3.0], [4.0, 30.0, 6.0])];
const GOLEM_LEG_L: [Cube; 1] = [c([37.0, 0.0], [-3.5, -3.0, -3.0], [6.0, 16.0, 5.0])];
const GOLEM_LEG_R: [Cube; 1] = [c([60.0, 0.0], [-3.5, -3.0, -3.0], [6.0, 16.0, 5.0]).flip()];

static GOLEM_PARTS: [MobPart; 7] = [
    part("head", &GOLEM_HEAD, [0.0, -7.0, -2.0]).look(),
    part("body", &GOLEM_BODY, [0.0, -7.0, 0.0]),
    part("waist", &GOLEM_WAIST, [0.0, -7.0, 0.0]),
    part("right_arm", &GOLEM_ARM_R, [0.0, -7.0, 0.0]).anim(PartAnim::GolemArm { side: 1.0 }),
    part("left_arm", &GOLEM_ARM_L, [0.0, -7.0, 0.0]).anim(PartAnim::GolemArm { side: -1.0 }),
    part("left_leg", &GOLEM_LEG_L, [-4.0, 11.0, 0.0]).anim(PartAnim::GolemLeg { side: -1.0 }),
    part("right_leg", &GOLEM_LEG_R, [5.0, 11.0, 0.0]).anim(PartAnim::GolemLeg { side: 1.0 }),
];

const PLAYER_HEAD: [Cube; 2] = [
    c([0.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0]),
    c([32.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0]).grow(0.5),
];
const PLAYER_BODY: [Cube; 2] = [
    c([16.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]),
    c([16.0, 32.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_ARM_R: [Cube; 2] = [
    c([40.0, 16.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0]),
    c([40.0, 32.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_ARM_L: [Cube; 2] = [
    c([32.0, 48.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]),
    c([48.0, 48.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_LEG_R: [Cube; 2] = [
    c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]),
    c([0.0, 32.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_LEG_L: [Cube; 2] = [
    c([16.0, 48.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]),
    c([0.0, 48.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).grow(0.25),
];

static PLAYER_PARTS: [MobPart; 6] = [
    part("head", &PLAYER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &PLAYER_BODY, [0.0, 0.0, 0.0]),
    part("right_arm", &PLAYER_ARM_R, [-5.0, 2.0, 0.0]).arm(PI),
    part("left_arm", &PLAYER_ARM_L, [5.0, 2.0, 0.0]).arm(0.0),
    part("right_leg", &PLAYER_LEG_R, [-1.9, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &PLAYER_LEG_L, [1.9, 12.0, 0.0]).limb(PI, LEG_SWING),
];

pub const MOB_MODELS: [MobModel; 14] = [
    model(
        "minecraft:zombie",
        "assets/minecraft/textures/entity/zombie/zombie.png",
        [64, 64],
        1.0,
        &ZOMBIE_PARTS,
    ),
    model(
        "minecraft:skeleton",
        "assets/minecraft/textures/entity/skeleton/skeleton.png",
        [64, 32],
        1.0,
        &SKELETON_PARTS,
    ),
    model(
        "minecraft:creeper",
        "assets/minecraft/textures/entity/creeper/creeper.png",
        [64, 32],
        1.0,
        &CREEPER_PARTS,
    ),
    model(
        "minecraft:spider",
        "assets/minecraft/textures/entity/spider/spider.png",
        [64, 32],
        1.0,
        &SPIDER_PARTS,
    ),
    model(
        "minecraft:enderman",
        "assets/minecraft/textures/entity/enderman/enderman.png",
        [64, 32],
        1.0,
        &ENDERMAN_PARTS,
    ),
    model(
        "minecraft:witch",
        "assets/minecraft/textures/entity/witch.png",
        [64, 128],
        0.9375,
        &WITCH_PARTS,
    ),
    model(
        "minecraft:pig",
        "assets/minecraft/textures/entity/pig/temperate_pig.png",
        [64, 64],
        1.0,
        &PIG_PARTS,
    ),
    model(
        "minecraft:cow",
        "assets/minecraft/textures/entity/cow/temperate_cow.png",
        [64, 64],
        1.0,
        &COW_PARTS,
    ),
    MobModel {
        name: "minecraft:sheep",
        texture: "assets/minecraft/textures/entity/sheep/sheep.png",
        tex_size: [64, 32],
        overlay_texture: Some("assets/minecraft/textures/entity/sheep/sheep_wool.png"),
        scale: 1.0,
        parts: &SHEEP_PARTS,
    },
    model(
        "minecraft:chicken",
        "assets/minecraft/textures/entity/chicken/temperate_chicken.png",
        [64, 32],
        1.0,
        &CHICKEN_PARTS,
    ),
    model(
        "minecraft:wolf",
        "assets/minecraft/textures/entity/wolf/wolf.png",
        [64, 32],
        1.0,
        &WOLF_PARTS,
    ),
    model(
        "minecraft:villager",
        "assets/minecraft/textures/entity/villager/villager.png",
        [64, 64],
        0.9375,
        &VILLAGER_PARTS,
    ),
    model(
        "minecraft:iron_golem",
        "assets/minecraft/textures/entity/iron_golem/iron_golem.png",
        [128, 128],
        1.0,
        &GOLEM_PARTS,
    ),
    model(
        "minecraft:player",
        "assets/minecraft/textures/entity/player/wide/steve.png",
        [64, 64],
        0.9375,
        &PLAYER_PARTS,
    ),
];

pub fn mob_model(name: &str) -> Option<&'static MobModel> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    MOB_MODELS
        .iter()
        .find(|m| m.name.strip_prefix("minecraft:") == Some(short))
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MobPose {
    pub position: Vec3,
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    pub on_ground: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobQuad {
    pub corners: [Vec3; 4],
    pub uvs: [[f32; 2]; 4],
    pub normal: Vec3,
    pub part: &'static str,
    pub overlay: bool,
}

fn triangle(p: f32, q: f32) -> f32 {
    ((p % q - q * 0.5).abs() - q * 0.25) / (q * 0.25)
}

fn animate(joints: &mut [Joint], parts: &[MobPart], pose: &MobPose) {
    let stride = pose.limb_swing * LIMB_FREQUENCY;
    let amount = pose.limb_amount;
    let flap = if pose.on_ground {
        0.0
    } else {
        (pose.age * 0.9).sin() + 1.0
    };
    let f = (pose.swing * PI).sin();
    let f1 = ((1.0 - (1.0 - pose.swing) * (1.0 - pose.swing)) * PI).sin();
    let sway = (pose.age * 0.09).cos() * 0.05 + 0.05;
    let bob = (pose.age * 0.067).sin() * 0.05;
    let raise = -FRAC_PI_2 - (f * 1.2 - f1 * 0.4);
    let golem_t = triangle(pose.limb_swing, 13.0);
    const SPIDER_Z: [f32; 8] = [
        -PI / 4.0,
        PI / 4.0,
        -PI / 4.0 * 0.74,
        PI / 4.0 * 0.74,
        -PI / 4.0 * 0.74,
        PI / 4.0 * 0.74,
        -PI / 4.0,
        PI / 4.0,
    ];
    const SPIDER_Y: [f32; 8] = [
        FRAC_PI_8 * 2.0,
        -FRAC_PI_8 * 2.0,
        FRAC_PI_8,
        -FRAC_PI_8,
        -FRAC_PI_8,
        FRAC_PI_8,
        -FRAC_PI_8 * 2.0,
        FRAC_PI_8 * 2.0,
    ];
    let spider_d = [
        -((stride * 2.0).cos() * 0.4) * amount,
        -((stride * 2.0 + PI).cos() * 0.4) * amount,
        -((stride * 2.0 + PI / 2.0).cos() * 0.4) * amount,
        -((stride * 2.0 + PI * 1.5).cos() * 0.4) * amount,
    ];
    let spider_l = [
        (stride.sin() * 0.4).abs() * amount,
        ((stride + PI).sin() * 0.4).abs() * amount,
        ((stride + PI / 2.0).sin() * 0.4).abs() * amount,
        ((stride + PI * 1.5).sin() * 0.4).abs() * amount,
    ];
    for (i, part) in parts.iter().enumerate() {
        let a = &mut joints[i].angles;
        match part.anim {
            PartAnim::Static => {}
            PartAnim::Look => {
                a.y = pose.head_yaw.to_radians();
                a.x = pose.head_pitch.to_radians();
            }
            PartAnim::Limb { phase, gain, clamp } => {
                a.x = (stride + phase).cos() * gain * amount;
                if clamp > 0.0 {
                    a.x = a.x.clamp(-clamp, clamp);
                }
            }
            PartAnim::Arm { phase } => {
                a.x = (stride + phase).cos() * amount;
            }
            PartAnim::RaisedArm { side } => {
                if side > 0.0 {
                    *a = Vec3::new(raise + bob, -(0.1 - f * 0.6), sway);
                } else {
                    *a = Vec3::new(raise - bob, 0.1 - f * 0.6, -sway);
                }
            }
            PartAnim::SpiderLeg { index } => {
                let i = usize::from(index.min(7));
                let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                a.z = SPIDER_Z[i] + sign * spider_l[i / 2];
                a.y = SPIDER_Y[i] + sign * spider_d[i / 2];
            }
            PartAnim::Wing { side } => {
                a.z = side * flap;
            }
            PartAnim::GolemLeg { side } => {
                a.x = side * 1.5 * golem_t * amount;
            }
            PartAnim::GolemArm { side } => {
                a.x = (-0.2 + side * 1.5 * golem_t) * amount;
            }
            PartAnim::Tail => {
                a.x = PI / 5.0 + (pose.age * 0.1).sin() * 0.1;
            }
        }
    }
}

fn cube_box(cube: &Cube) -> SkinBox {
    SkinBox {
        part: PartKind::Head,
        uv: cube.uv,
        origin: Vec3::from(cube.origin),
        size: Vec3::from(cube.size),
        inflate: cube.inflate,
        outer: false,
        mirror: cube.mirror,
    }
}

impl MobModel {
    pub fn load_textures(&self, jar: &mut VersionJar) -> Option<(Image, Option<Image>)> {
        let [width, height] = self.tex_size;
        let base = jar.entity_texture(self.texture, width, height)?;
        let overlay = self
            .overlay_texture
            .and_then(|path| jar.entity_texture(path, width, height));
        Some((base, overlay))
    }

    pub fn quads(&self, pose: &MobPose) -> Vec<MobQuad> {
        let mut joints = [Joint {
            pivot: Vec3::ZERO,
            angles: Vec3::ZERO,
        }; MAX_PARTS];
        for (joint, part) in joints.iter_mut().zip(self.parts) {
            joint.pivot = Vec3::from(part.pivot);
            joint.angles = Vec3::from(part.angles);
        }
        animate(&mut joints, self.parts, pose);
        let root = Mat4::from_translation(pose.position)
            * Mat4::from_rotation_y((180.0 - pose.body_yaw).to_radians())
            * Mat4::from_scale(Vec3::new(-self.scale, -self.scale, self.scale))
            * Mat4::from_translation(Vec3::new(0.0, -MODEL_LIFT, 0.0));
        let u_inv = 1.0 / self.tex_size[0] as f32;
        let v_inv = 1.0 / self.tex_size[1] as f32;
        let mut mats = [Mat4::IDENTITY; MAX_PARTS];
        let mut out = Vec::new();
        for (i, part) in self.parts.iter().enumerate().take(MAX_PARTS) {
            let group = if part.parent == NO_PARENT {
                root
            } else {
                mats[usize::from(part.parent)]
            };
            let m = group * joints[i].matrix();
            mats[i] = m;
            for cube in part.cubes {
                if cube.size == [0.0; 3] {
                    continue;
                }
                for face in box_faces(&cube_box(cube)) {
                    let corners = face
                        .corners
                        .map(|corner| m.transform_point3(corner * PIXEL));
                    let [u0, v0, u1, v1] = face.uv;
                    out.push(MobQuad {
                        corners,
                        uvs: [
                            [u0 * u_inv, v0 * v_inv],
                            [u1 * u_inv, v0 * v_inv],
                            [u1 * u_inv, v1 * v_inv],
                            [u0 * u_inv, v1 * v_inv],
                        ],
                        normal: m.transform_vector3(face.normal).normalize_or_zero(),
                        part: part.name,
                        overlay: part.overlay,
                    });
                }
            }
        }
        out
    }

    pub fn quad_count(&self) -> usize {
        self.parts
            .iter()
            .flat_map(|p| p.cubes.iter())
            .filter(|cb| cb.size != [0.0; 3])
            .count()
            * 6
    }
}

pub fn build_quads(name: &str, pose: &MobPose) -> Option<Vec<MobQuad>> {
    mob_model(name).map(|m| m.quads(pose))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose() -> MobPose {
        MobPose {
            position: Vec3::new(1.0, 64.0, -3.0),
            body_yaw: 0.0,
            head_yaw: 0.0,
            head_pitch: 0.0,
            limb_swing: 0.0,
            limb_amount: 0.0,
            age: 0.0,
            swing: 0.0,
            on_ground: true,
        }
    }

    #[test]
    fn texture_paths_are_loadable_entity_textures() {
        for model in &MOB_MODELS {
            let paths = std::iter::once(model.texture).chain(model.overlay_texture);
            for path in paths {
                assert!(
                    path.starts_with("assets/minecraft/textures/entity/") && path.ends_with(".png"),
                    "{}: {path}",
                    model.name
                );
            }
            assert!(model.tex_size[0] > 0 && model.tex_size[1] > 0);
        }
    }

    #[test]
    fn resolver_hit_and_miss() {
        assert!(mob_model("minecraft:zombie").is_some());
        assert!(mob_model("zombie").is_some());
        assert!(mob_model("minecraft:player").is_some());
        assert_eq!(
            mob_model("minecraft:zombie").unwrap().name,
            "minecraft:zombie"
        );
        assert!(mob_model("minecraft:warden").is_none());
        assert!(mob_model("ender_dragon").is_none());
        assert!(mob_model("notamod:zombie").is_none());
        assert!(mob_model("").is_none());
    }

    #[test]
    fn enderman_legs_start_at_the_hip_and_arms_above_the_shoulder() {
        let parts = mob_model("minecraft:enderman").unwrap().parts;
        let origin = |name: &str| {
            parts
                .iter()
                .find(|part| part.name == name)
                .map(|part| part.cubes[0].origin)
        };
        for arm in ["right_arm", "left_arm"] {
            assert_eq!(origin(arm), Some([-1.0, -2.0, -1.0]), "{arm}");
        }
        for leg in ["right_leg", "left_leg"] {
            assert_eq!(origin(leg), Some([-1.0, 0.0, -1.0]), "{leg}");
        }
    }

    #[test]
    fn texture_paths() {
        let m = mob_model("minecraft:zombie").unwrap();
        assert_eq!(
            m.texture,
            "assets/minecraft/textures/entity/zombie/zombie.png"
        );
        assert_eq!(m.tex_size, [64, 64]);
        let pig = mob_model("minecraft:pig").unwrap();
        assert!(pig.texture.ends_with("entity/pig/temperate_pig.png"));
        let cow = mob_model("minecraft:cow").unwrap();
        assert!(cow.texture.ends_with("entity/cow/temperate_cow.png"));
        let golem = mob_model("minecraft:iron_golem").unwrap();
        assert!(golem.texture.ends_with("entity/iron_golem/iron_golem.png"));
        assert_eq!(golem.tex_size, [128, 128]);
        let sheep = mob_model("minecraft:sheep").unwrap();
        assert_eq!(
            sheep.overlay_texture,
            Some("assets/minecraft/textures/entity/sheep/sheep_wool.png")
        );
    }

    #[test]
    fn quad_counts() {
        assert_eq!(
            mob_model("minecraft:zombie").unwrap().quads(&pose()).len(),
            36
        );
        assert_eq!(
            mob_model("minecraft:skeleton")
                .unwrap()
                .quads(&pose())
                .len(),
            36
        );
        assert_eq!(
            mob_model("minecraft:creeper").unwrap().quads(&pose()).len(),
            36
        );
        assert_eq!(
            mob_model("minecraft:spider").unwrap().quads(&pose()).len(),
            66
        );
        assert_eq!(
            mob_model("minecraft:enderman")
                .unwrap()
                .quads(&pose())
                .len(),
            36
        );
        assert_eq!(mob_model("minecraft:pig").unwrap().quads(&pose()).len(), 42);
        assert_eq!(mob_model("minecraft:cow").unwrap().quads(&pose()).len(), 60);
        assert_eq!(
            mob_model("minecraft:sheep").unwrap().quads(&pose()).len(),
            72
        );
        assert_eq!(
            mob_model("minecraft:chicken").unwrap().quads(&pose()).len(),
            48
        );
        assert_eq!(
            mob_model("minecraft:wolf").unwrap().quads(&pose()).len(),
            66
        );
        assert_eq!(
            mob_model("minecraft:villager")
                .unwrap()
                .quads(&pose())
                .len(),
            54
        );
        assert_eq!(
            mob_model("minecraft:witch").unwrap().quads(&pose()).len(),
            84
        );
        assert_eq!(
            mob_model("minecraft:iron_golem")
                .unwrap()
                .quads(&pose())
                .len(),
            48
        );
        assert_eq!(
            mob_model("minecraft:player").unwrap().quads(&pose()).len(),
            72
        );
        assert_eq!(mob_model("minecraft:zombie").unwrap().quad_count(), 36);
    }

    #[test]
    fn zombie_head_uv_and_size() {
        let m = mob_model("minecraft:zombie").unwrap();
        let head = &m.parts[usize::from(BIPED_HEAD)];
        assert_eq!(head.name, "head");
        assert_eq!(head.cubes[0].origin, [-4.0, -8.0, -4.0]);
        assert_eq!(head.cubes[0].size, [8.0, 8.0, 8.0]);
        assert_eq!(head.cubes[0].uv, [0.0, 0.0]);
        let quads = m.quads(&pose());
        let front = quads[0];
        assert_eq!(front.part, "head");
        assert!((front.normal - Vec3::Z).length() < 1e-4);
        assert_eq!(front.uvs[0], [8.0 / 64.0, 8.0 / 64.0]);
        assert_eq!(front.uvs[2], [16.0 / 64.0, 16.0 / 64.0]);
    }

    #[test]
    fn cow_muzzle_and_udder() {
        let m = mob_model("minecraft:cow").unwrap();
        let head = &m.parts[0];
        assert_eq!(head.cubes[3].size, [6.0, 3.0, 1.0]);
        assert_eq!(head.cubes[3].uv, [0.0, 32.0]);
        let body = &m.parts[1];
        assert_eq!(body.cubes[0].size, [12.0, 18.0, 10.0]);
        assert_eq!(body.cubes[0].uv, [18.0, 4.0]);
        assert_eq!(body.cubes[1].uv, [52.0, 0.0]);
    }

    #[test]
    fn spider_parts_and_legs() {
        let m = mob_model("minecraft:spider").unwrap();
        assert_eq!(m.parts.len(), 11);
        let body = &m.parts[2];
        assert_eq!(body.cubes[0].size, [10.0, 8.0, 12.0]);
        assert_eq!(body.cubes[0].uv, [0.0, 12.0]);
        let leg = &m.parts[3];
        assert_eq!(leg.cubes[0].size, [16.0, 2.0, 2.0]);
        assert_eq!(leg.cubes[0].uv, [18.0, 0.0]);
    }

    #[test]
    fn posed_quads_are_finite_and_hit_world_position() {
        let moving = MobPose {
            limb_swing: 2.5,
            limb_amount: 0.8,
            head_yaw: 30.0,
            head_pitch: -10.0,
            age: 5.0,
            ..pose()
        };
        for m in &MOB_MODELS {
            for q in m.quads(&moving) {
                assert!(q.corners.iter().all(|c| c.is_finite()));
                assert!(
                    q.uvs
                        .iter()
                        .all(|uv| { uv[0] >= 0.0 && uv[0] <= 1.0 && uv[1] >= 0.0 && uv[1] <= 1.0 })
                );
            }
        }
        let z = mob_model("minecraft:zombie").unwrap();
        let quads = z.quads(&pose());
        let near = quads
            .iter()
            .flat_map(|q| q.corners.iter())
            .map(|c| c.distance(moving.position))
            .fold(f32::MAX, f32::min);
        assert!(near < 3.0);
    }

    #[test]
    fn build_quads_by_name() {
        let quads = build_quads("minecraft:creeper", &pose()).unwrap();
        assert_eq!(quads.len(), 36);
        assert!(build_quads("minecraft:phantom", &pose()).is_none());
    }
}
