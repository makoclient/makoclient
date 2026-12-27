//! Draws the bodies of 1.8.9 mobs and the layers that share their shape.

use glam::{Mat3, Mat4};
use mako_assets::MobTexture;

use crate::entities::{EntityMesh, Glow, GlowSheet};
use crate::mob_model::{
    HURT_TINT, MobInstance, MobKind, armour_scroll, creeper_flash, cube_box, dye_color,
    texture_origin,
};
use crate::mob_parts::{Cube, NO_PARENT, SLIME_OUTER};
use crate::mob_rig::Pose;
use crate::player_model::{InventoryLook, inventory_matrix};
use crate::ui::Color;

pub(crate) const WHITE: Color = [1.0; 4];
const CREEPER_CHARGE_GROW: f32 = 2.0;
const WITHER_ARMOUR_GROW: f32 = 0.5;
const PIG_SADDLE_GROW: f32 = 0.5;
const CHARGE_TINT: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sides {
    /// Shows the insides of its boxes as well.
    Both,
    Outer,
    /// `Outer` for a matrix that mirrors.
    OuterMirrored,
}

/// Cubes at their place.
pub(crate) struct Placed {
    pub cubes: &'static [Cube],
    pub at: Mat4,
    pub overlay: bool,
    pub sides: Sides,
}

impl Placed {
    pub fn new(cubes: &'static [Cube], at: Mat4) -> Self {
        Self {
            cubes,
            at,
            overlay: false,
            sides: Sides::Both,
        }
    }
}

/// The red of a hurt mob, or as a negative value the white of a creeper about to blow up.
pub(crate) fn flash(p: &MobInstance) -> f32 {
    if p.hurt || p.death > 0.0 {
        return HURT_TINT;
    }
    let white = if p.kind == MobKind::Creeper {
        creeper_flash(p.swell)
    } else {
        p.flash
    };
    -white.clamp(0.0, 1.0)
}

fn placed(pose: &Pose) -> Vec<Placed> {
    let mut out: Vec<Placed> = Vec::with_capacity(pose.spec.parts.len());
    for (i, part) in pose.spec.parts.iter().enumerate() {
        let at = if part.parent == NO_PARENT {
            pose.part(i)
        } else {
            out[usize::from(part.parent)].at * pose.rig.matrix(i)
        };
        out.push(Placed {
            overlay: part.overlay,
            ..Placed::new(part.cubes, at)
        });
    }
    out
}

impl EntityMesh {
    pub fn mob(&mut self, p: &MobInstance) {
        self.mob_transformed(p, None);
    }

    pub fn spawner_mob(&mut self, p: &MobInstance, transform: Mat4) {
        self.mob_transformed(p, Some(transform));
    }

    pub fn inventory_mob(
        &mut self,
        mob: &MobInstance,
        (x, y): (f32, f32),
        (mouse_dx, mouse_dy): (f32, f32),
        scale: f32,
    ) {
        let look = InventoryLook::new(mouse_dx, mouse_dy);
        let mob = MobInstance {
            body_yaw: look.body_yaw,
            head_yaw: look.body_yaw + look.head_yaw,
            head_pitch: look.head_pitch,
            ..*mob
        };
        self.mob_transformed(&mob, Some(inventory_matrix(x, y, scale, look)));
    }

    fn mob_transformed(&mut self, p: &MobInstance, transform: Option<Mat4>) {
        let pose = Pose::new(p, self.eye, transform);
        let extra = [1.0, flash(p)];
        self.living_in(p.light, |mesh| match p.kind {
            MobKind::Horse => mesh.body(p, |mesh| mesh.horse(&pose, extra)),
            MobKind::Dragon => mesh.between_quads(true, |mesh| mesh.dragon(&pose, extra)),
            _ => mesh.common_mob(&pose, extra),
        });
    }

    /// What disappears when a mob is invisible, unlike some of its layers.
    fn body(&mut self, p: &MobInstance, draw: impl FnOnce(&mut Self)) {
        if !p.look.invisible {
            draw(self);
        } else if self.sees_invisible {
            self.as_ghost(draw);
        }
    }

    fn common_mob(&mut self, pose: &Pose, extra: [f32; 2]) {
        let p = &pose.mob;
        let parts = placed(pose);
        let fur = [p.dim, p.dim, p.dim, 1.0];
        self.body(p, |mesh| {
            for part in parts.iter().filter(|part| !part.overlay) {
                mesh.cubes(part, pose.spec.texture, fur, extra);
            }
        });
        let [r, g, b] = p.dye.unwrap_or_else(|| dye_color(p.look.color));
        let dye = [r, g, b, 1.0];
        match p.kind {
            MobKind::Sheep if p.look.bits == 0 && !p.look.invisible => {
                for wool in parts.iter().filter(|part| part.overlay) {
                    self.cubes(wool, MobTexture::SheepFur, dye, extra);
                }
            }
            MobKind::Wolf if p.look.bits & 4 != 0 && !p.look.invisible => {
                for part in &parts {
                    self.cubes(part, MobTexture::WolfCollar, dye, extra);
                }
            }
            MobKind::Slime if !p.look.invisible => {
                let gel = Placed::new(SLIME_OUTER[0].cubes, pose.root);
                self.blended = true;
                self.full_normals = true;
                self.cubes(&gel, pose.spec.texture, WHITE, extra);
                self.full_normals = false;
                self.blended = false;
            }
            MobKind::Pig if p.look.bits != 0 => {
                let origin = texture_origin(MobTexture::PigSaddle);
                let plain = [1.0, 0.0];
                for part in &parts {
                    for cube in part.cubes {
                        let cube = cube_box(&cube.grow(cube.inflate + PIG_SADDLE_GROW));
                        self.skin_box(&cube, part.at, Mat3::IDENTITY, origin, WHITE, plain);
                    }
                }
            }
            _ => {}
        }
        if let Some((glow, grow)) = glow(p) {
            for part in &parts {
                self.glowing(part, &glow, grow);
            }
        }
    }

    pub(crate) fn cubes(
        &mut self,
        part: &Placed,
        texture: MobTexture,
        tint: Color,
        extra: [f32; 2],
    ) {
        let living = self.living;
        self.living = living && part.sides == Sides::Both;
        self.mirrored = part.sides == Sides::OuterMirrored;
        let origin = texture_origin(texture);
        let light = Mat3::IDENTITY;
        for cube in part.cubes {
            self.skin_box(&cube_box(cube), part.at, light, origin, tint, extra);
        }
        self.living = living;
        self.mirrored = false;
    }

    pub(crate) fn glowing(&mut self, part: &Placed, glow: &Glow, grow: f32) {
        for cube in part.cubes {
            let cube = cube_box(&cube.grow(cube.inflate + grow));
            self.glow_box(&cube, part.at, glow);
        }
    }
}

/// Eyes that shine in the dark, or the charge around a mob, and how far it stands off.
fn glow(p: &MobInstance) -> Option<(Glow, f32)> {
    let charge = |texture, scroll, size| Glow {
        origin: texture_origin(texture),
        tint: CHARGE_TINT,
        scroll,
        size,
        eyes: false,
    };
    Some(match p.kind {
        MobKind::Spider | MobKind::CaveSpider if !p.look.invisible => {
            (Glow::eyes(MobTexture::SpiderEyes, GlowSheet::Wide), 0.0)
        }
        MobKind::Enderman => (Glow::eyes(MobTexture::EndermanEyes, GlowSheet::Wide), 0.0),
        MobKind::Creeper if p.look.bits != 0 => {
            let scroll = armour_scroll(p.age);
            let glow = charge(MobTexture::CreeperArmor, scroll, GlowSheet::Wide);
            (glow, CREEPER_CHARGE_GROW)
        }
        MobKind::Wither if p.look.armoured => {
            let scroll = [
                ((p.age * 0.02).cos() * 3.0).rem_euclid(1.0) * 64.0,
                (p.age * 0.01).fract() * 64.0,
            ];
            let glow = charge(MobTexture::WitherArmor, scroll, GlowSheet::Square);
            (glow, WITHER_ARMOUR_GROW)
        }
        _ => return None,
    })
}
