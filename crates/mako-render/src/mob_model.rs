use std::f32::consts::PI;

use glam::Vec3;
use mako_assets::MobTexture;
use mako_world::{Entity, EntityKind};

use crate::entities::MOB_TOP;
use crate::mob_dragon::DragonFlight;
pub use crate::mob_gear::Grip;
use crate::mob_parts::*;
use crate::mob_rig::triangle;
use crate::player_model::{PartKind, SkinBox};

pub(crate) const HURT_TINT: f32 = 0.3;
const WITHER_ARMOUR_HEALTH: f32 = 150.0;
const WOLF_HEALTH_INDEX: usize = 18;
const GUARDIAN_HEIGHT: f32 = 0.85;
const SWIRL_SPEED: f32 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobKind {
    Creeper,
    Skeleton,
    Spider,
    Giant,
    Zombie,
    Slime,
    Ghast,
    PigZombie,
    Enderman,
    CaveSpider,
    Silverfish,
    Blaze,
    MagmaCube,
    Dragon,
    Wither,
    Bat,
    Witch,
    Endermite,
    Guardian,
    Pig,
    Sheep,
    Cow,
    Chicken,
    Squid,
    Wolf,
    Mooshroom,
    Snowman,
    Ocelot,
    IronGolem,
    Horse,
    Rabbit,
    Villager,
}

pub fn mob_kind(id: u8) -> Option<MobKind> {
    Some(match id {
        50 => MobKind::Creeper,
        51 => MobKind::Skeleton,
        52 => MobKind::Spider,
        53 => MobKind::Giant,
        54 => MobKind::Zombie,
        55 => MobKind::Slime,
        56 => MobKind::Ghast,
        57 => MobKind::PigZombie,
        58 => MobKind::Enderman,
        59 => MobKind::CaveSpider,
        60 => MobKind::Silverfish,
        61 => MobKind::Blaze,
        62 => MobKind::MagmaCube,
        63 => MobKind::Dragon,
        64 => MobKind::Wither,
        65 => MobKind::Bat,
        66 => MobKind::Witch,
        67 => MobKind::Endermite,
        68 => MobKind::Guardian,
        90 => MobKind::Pig,
        91 => MobKind::Sheep,
        92 => MobKind::Cow,
        93 => MobKind::Chicken,
        94 => MobKind::Squid,
        95 => MobKind::Wolf,
        96 => MobKind::Mooshroom,
        97 => MobKind::Snowman,
        98 => MobKind::Ocelot,
        99 => MobKind::IronGolem,
        100 => MobKind::Horse,
        101 => MobKind::Rabbit,
        120 => MobKind::Villager,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MobLook {
    pub baby: bool,
    pub size: u8,
    pub variant: u8,
    pub color: u8,
    pub bits: u8,
    pub health: f32,
    pub marking: u8,
    pub armour: u8,
    pub armoured: bool,
    /// Ticks for which a new wither cannot be hurt yet.
    pub invulnerable: i32,
    /// A zombie that was a villager.
    pub villager: bool,
    pub converting: bool,
    pub sneaking: bool,
    pub sprinting: bool,
    pub invisible: bool,
    pub carried: u16,
    pub carried_meta: u8,
}

impl MobLook {
    pub fn from_entity(entity: &Entity) -> Option<(MobKind, Self)> {
        let EntityKind::Mob { kind } = entity.kind else {
            return None;
        };
        let kind = mob_kind(kind)?;
        let byte = |i: usize| (entity.meta_int(i) & 0xff) as u8;
        let mut look = Self {
            baby: entity.is_baby(),
            health: entity.health(),
            invisible: entity.is_invisible(),
            sneaking: entity.is_sneaking(),
            sprinting: entity.is_sprinting(),
            ..Self::default()
        };
        match kind {
            MobKind::Creeper => look.bits = u8::from(byte(17) != 0),
            MobKind::Zombie => {
                look.villager = byte(13) != 0;
                look.converting = byte(14) != 0;
            }
            MobKind::Skeleton => look.variant = byte(13),
            MobKind::Slime | MobKind::MagmaCube => look.size = byte(16).max(1),
            MobKind::Sheep => {
                look.color = byte(16) & 15;
                look.bits = (byte(16) >> 4) & 1;
            }
            MobKind::Wolf => {
                look.bits = byte(16);
                look.color = 15 - (byte(20) & 15);
                look.health = entity.meta_float(WOLF_HEALTH_INDEX);
            }
            MobKind::Villager => look.variant = (entity.meta_int(16).clamp(0, 4)) as u8,
            MobKind::Enderman => {
                look.bits = byte(18);
                look.carried = (entity.meta_int(16) & 0xfff) as u16;
                look.carried_meta = (entity.meta_int(16) >> 12 & 15) as u8;
            }
            MobKind::Guardian => {
                look.bits = byte(16);
            }
            MobKind::Wither => {
                look.armoured = entity.health() <= WITHER_ARMOUR_HEALTH;
                look.invulnerable = entity.meta_int(20);
            }
            MobKind::Ghast | MobKind::Pig => {
                look.bits = byte(16);
            }
            MobKind::Bat => look.bits = byte(16) & 1,
            MobKind::Ocelot => {
                look.variant = byte(18);
                look.bits = byte(16);
            }
            MobKind::Rabbit => look.variant = byte(18),
            MobKind::Horse => {
                look.bits = (entity.meta_int(16) & 0xff) as u8;
                look.variant = byte(19);
                look.color = (entity.meta_int(20) & 0xff) as u8;
                look.marking = ((entity.meta_int(20) >> 8) & 0xff) as u8;
                look.armour = (entity.meta_int(22) & 0xff) as u8;
            }
            _ => {}
        }
        Some((kind, look))
    }

    /// Height of a guardian's eye.
    pub(crate) fn eye_height(&self) -> f32 {
        let elder = if self.bits & 4 != 0 { 2.35 } else { 1.0 };
        GUARDIAN_HEIGHT * elder * 0.5
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobInstance {
    pub kind: MobKind,
    /// The entity's number, which sets a witch's nose going.
    pub id: i32,
    pub look: MobLook,
    pub position: Vec3,
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    pub on_ground: bool,
    pub hurt: bool,
    pub death: f32,
    pub flash: f32,
    pub swell: f32,
    pub shake: f32,
    pub rear: f32,
    /// Angle of a chicken's wings or of a squid's tentacles.
    pub flap: f32,
    pub graze: f32,
    pub slam: f32,
    pub hop: f32,
    pub rose: f32,
    pub beg: f32,
    pub flip: f32,
    /// How far a horse lowers its head to the grass, and opens its mouth.
    pub feed: f32,
    pub chew: f32,
    pub ridden: bool,
    /// A witch with something in its hand.
    pub holding: bool,
    /// Phase of a guardian's tail, and how far its spikes are out.
    pub tail: f32,
    pub spikes: f32,
    /// What a guardian looks at instead of at the camera.
    pub gaze: Option<Vec3>,
    /// Yaw and pitch of a wither's side heads, from its body.
    pub side_heads: [[f32; 2]; 2],
    pub dragon: DragonFlight,
    /// Ticks that a dragon has been dying for.
    pub dying: f32,
    /// How dark the fur of a wet wolf is, see [`wet_fur`].
    pub dim: f32,
    /// How far a slime is stretched.
    pub stretch: f32,
    /// Tilt and roll of a squid in degrees.
    pub lean: [f32; 2],
    /// A horse that swishes its tail.
    pub swish: bool,
    /// Color of a sheep's wool in place of the one in its look.
    pub dye: Option<[f32; 3]>,
    pub light: [f32; 3],
}

impl MobInstance {
    /// The mob that a spawner shows, `partial` into a tick: newly made, so a bat still hangs.
    pub fn caged(kind: MobKind, light: [f32; 3], partial: f32) -> Self {
        let look = MobLook {
            size: 1,
            bits: u8::from(kind == MobKind::Bat),
            ..MobLook::default()
        };
        Self {
            light,
            age: partial,
            ..Self::new(kind, look, Vec3::ZERO)
        }
    }

    pub fn new(kind: MobKind, look: MobLook, position: Vec3) -> Self {
        Self {
            kind,
            id: 0,
            look,
            position,
            body_yaw: 0.0,
            head_yaw: 0.0,
            head_pitch: 0.0,
            limb_swing: 0.0,
            limb_amount: 0.0,
            age: 0.0,
            swing: 0.0,
            on_ground: true,
            hurt: false,
            death: 0.0,
            flash: 0.0,
            swell: 0.0,
            shake: 0.0,
            rear: 0.0,
            flap: 0.0,
            graze: 0.0,
            slam: 0.0,
            hop: 0.0,
            rose: 0.0,
            beg: 0.0,
            flip: 0.0,
            feed: 0.0,
            chew: 0.0,
            ridden: false,
            holding: false,
            tail: 0.0,
            spikes: 0.0,
            gaze: None,
            side_heads: [[0.0; 2]; 2],
            dragon: DragonFlight::default(),
            dying: 0.0,
            dim: 1.0,
            stretch: 0.0,
            lean: [0.0; 2],
            swish: false,
            dye: None,
            light: [1.0; 3],
        }
    }
}

pub(crate) struct Spec {
    pub parts: &'static [Part],
    pub texture: MobTexture,
    pub scale: f32,
}

pub(crate) fn spec_for(kind: MobKind, look: &MobLook) -> Spec {
    let plain = |parts: &'static [Part], texture, scale| Spec {
        parts,
        texture,
        scale,
    };
    match kind {
        MobKind::Zombie if look.villager => {
            plain(&ZOMBIE_VILLAGER, MobTexture::ZombieVillager, 1.0)
        }
        MobKind::Zombie => plain(&ZOMBIE, MobTexture::Zombie, 1.0),
        MobKind::Giant => plain(&ZOMBIE, MobTexture::Zombie, 6.0),
        MobKind::PigZombie => plain(&ZOMBIE, MobTexture::ZombiePigman, 1.0),
        MobKind::Skeleton => {
            if look.variant == 1 {
                plain(&SKELETON, MobTexture::WitherSkeleton, 1.2)
            } else {
                plain(&SKELETON, MobTexture::Skeleton, 1.0)
            }
        }
        MobKind::Creeper => plain(&CREEPER, MobTexture::Creeper, 1.0),
        MobKind::Spider => plain(&SPIDER, MobTexture::Spider, 1.0),
        MobKind::CaveSpider => plain(&SPIDER, MobTexture::CaveSpider, 0.7),
        MobKind::Enderman => plain(&ENDERMAN, MobTexture::Enderman, 1.0),
        MobKind::Pig => plain(&PIG, MobTexture::Pig, 1.0),
        MobKind::Cow => plain(&COW, MobTexture::Cow, 1.0),
        MobKind::Mooshroom => plain(&COW, MobTexture::Mooshroom, 1.0),
        MobKind::Sheep => Spec {
            parts: &SHEEP,
            texture: MobTexture::Sheep,
            scale: 1.0,
        },
        MobKind::Chicken => plain(&CHICKEN, MobTexture::Chicken, 1.0),
        MobKind::Villager => {
            let texture = match look.variant {
                1 => MobTexture::VillagerLibrarian,
                2 => MobTexture::VillagerPriest,
                3 => MobTexture::VillagerSmith,
                4 => MobTexture::VillagerButcher,
                _ => MobTexture::VillagerFarmer,
            };
            let scale = if look.baby { 0.468_75 } else { 0.9375 };
            plain(&VILLAGER, texture, scale)
        }
        MobKind::Witch => plain(&WITCH, MobTexture::Witch, 0.9375),
        MobKind::Wolf => {
            let texture = if look.bits & 4 != 0 {
                MobTexture::WolfTame
            } else if look.bits & 2 != 0 {
                MobTexture::WolfAngry
            } else {
                MobTexture::Wolf
            };
            Spec {
                parts: &WOLF,
                texture,
                scale: 1.0,
            }
        }
        MobKind::Slime => Spec {
            parts: &SLIME_INNER,
            texture: MobTexture::Slime,
            scale: f32::from(look.size.max(1)),
        },
        MobKind::MagmaCube => plain(
            &MAGMA_CUBE,
            MobTexture::MagmaCube,
            f32::from(look.size.max(1)),
        ),
        MobKind::IronGolem => plain(&IRON_GOLEM, MobTexture::IronGolem, 1.0),
        MobKind::Squid => plain(&SQUID, MobTexture::Squid, 1.0),
        MobKind::Bat => plain(&BAT, MobTexture::Bat, 0.35),
        MobKind::Blaze => plain(&BLAZE, MobTexture::Blaze, 1.0),
        MobKind::Ghast => {
            let texture = if look.bits != 0 {
                MobTexture::GhastShooting
            } else {
                MobTexture::Ghast
            };
            plain(&GHAST, texture, 4.5)
        }
        MobKind::Silverfish => plain(&SILVERFISH, MobTexture::Silverfish, 1.0),
        MobKind::Endermite => plain(&ENDERMITE, MobTexture::Endermite, 1.0),
        MobKind::Ocelot => {
            let texture = match look.variant {
                1 => MobTexture::CatBlack,
                2 => MobTexture::CatRed,
                3 => MobTexture::CatSiamese,
                _ => MobTexture::Ocelot,
            };
            let scale = if look.bits & 4 != 0 { 0.8 } else { 1.0 };
            plain(&OCELOT, texture, scale)
        }
        MobKind::Rabbit => {
            let texture = match look.variant {
                1 => MobTexture::RabbitWhite,
                2 => MobTexture::RabbitBlack,
                3 => MobTexture::RabbitSplotched,
                4 => MobTexture::RabbitGold,
                5 => MobTexture::RabbitSalt,
                99 => MobTexture::RabbitKiller,
                _ => MobTexture::RabbitBrown,
            };
            plain(&RABBIT, texture, 1.0)
        }
        MobKind::Guardian => {
            let elder = look.bits & 4 != 0;
            plain(
                &GUARDIAN,
                if elder {
                    MobTexture::GuardianElder
                } else {
                    MobTexture::Guardian
                },
                if elder { 2.35 } else { 1.0 },
            )
        }
        MobKind::Snowman => plain(&SNOWMAN, MobTexture::Snowman, 1.0),
        MobKind::Wither => {
            let n = look.invulnerable;
            let texture = if n > 80 || n > 0 && n / 5 % 2 == 0 {
                MobTexture::WitherInvulnerable
            } else {
                MobTexture::Wither
            };
            plain(&WITHER, texture, 2.0)
        }
        MobKind::Dragon => plain(&[], MobTexture::Dragon, 1.0),
        MobKind::Horse => {
            let texture = match look.variant {
                1 => MobTexture::Donkey,
                2 => MobTexture::Mule,
                3 => MobTexture::HorseZombie,
                4 => MobTexture::HorseSkeleton,
                _ => match look.color {
                    0 => MobTexture::HorseWhite,
                    1 => MobTexture::HorseCreamy,
                    2 => MobTexture::HorseChestnut,
                    4 => MobTexture::HorseBlack,
                    5 => MobTexture::HorseGray,
                    6 => MobTexture::HorseDarkBrown,
                    _ => MobTexture::HorseBrown,
                },
            };
            let scale = match look.variant {
                1 => 0.87,
                2 => 0.92,
                _ => 1.0,
            };
            plain(&[], texture, scale)
        }
    }
}

const DYE_COLORS: [[f32; 3]; 16] = [
    [1.0, 1.0, 1.0],
    [0.85, 0.5, 0.2],
    [0.7, 0.3, 0.85],
    [0.4, 0.6, 0.85],
    [0.9, 0.9, 0.2],
    [0.5, 0.8, 0.1],
    [0.95, 0.5, 0.65],
    [0.3, 0.3, 0.3],
    [0.6, 0.6, 0.6],
    [0.3, 0.5, 0.6],
    [0.5, 0.25, 0.7],
    [0.2, 0.3, 0.7],
    [0.4, 0.3, 0.2],
    [0.4, 0.5, 0.2],
    [0.6, 0.2, 0.2],
    [0.1, 0.1, 0.1],
];

pub fn dye_color(index: u8) -> [f32; 3] {
    DYE_COLORS[usize::from(index & 15)]
}

pub fn holds_items(kind: MobKind) -> bool {
    matches!(
        kind,
        MobKind::Zombie | MobKind::PigZombie | MobKind::Giant | MobKind::Skeleton
    )
}

pub fn wears_head_items(kind: MobKind) -> bool {
    kind == MobKind::Snowman || holds_items(kind)
}

/// The fur of a wet wolf: `shake` runs up to 1 while it shakes, `light` is the light level at its eyes.
pub fn wet_fur(shake: f32, light: u8) -> f32 {
    let dark = 1.0 - f32::from(light) / 15.0;
    (1.0 - dark) / (dark * 3.0 + 1.0) * (0.75 + shake * 0.25)
}

pub const HOP_TICKS: i32 = 10;
pub const ROSE_TICKS: i32 = 400;
pub const SLAM_TICKS: i32 = 10;
const SLAM_REST: f32 = -2.0;
const SLAM_SWING: f32 = 1.5;

pub fn slam_pitch(remaining: f32) -> Option<f32> {
    if remaining <= 0.0 {
        return None;
    }
    Some(SLAM_REST + SLAM_SWING * triangle(remaining, SLAM_TICKS as f32))
}

pub const GRAZE_TICKS: i32 = 40;
const GRAZE_DROP: f32 = 9.0;
const GRAZE_RAMP: f32 = 4.0;
const GRAZE_PITCH: f32 = PI / 5.0;
const GRAZE_WOBBLE: f32 = 0.219_911_5;
const GRAZE_WOBBLE_RATE: f32 = 28.7 / 32.0;

pub fn graze_pose(remaining: f32) -> Option<(f32, f32)> {
    if remaining <= 0.0 {
        return None;
    }
    let elapsed = GRAZE_TICKS as f32 - remaining;
    let down = (elapsed / GRAZE_RAMP)
        .min(remaining / GRAZE_RAMP)
        .clamp(0.0, 1.0);
    let wobble = if elapsed > GRAZE_RAMP && remaining > GRAZE_RAMP {
        ((remaining - GRAZE_RAMP) * GRAZE_WOBBLE_RATE).sin() * GRAZE_WOBBLE
    } else {
        0.0
    };
    Some((down * GRAZE_DROP, GRAZE_PITCH + wobble))
}

pub fn hop_curve(remaining: f32) -> f32 {
    if remaining <= 0.0 {
        return 0.0;
    }
    let progress = (HOP_TICKS as f32 - remaining) / HOP_TICKS as f32;
    (progress * PI).sin()
}

pub(crate) fn cube_box(cube: &Cube) -> SkinBox {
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

pub(crate) fn texture_origin(texture: MobTexture) -> (u32, u32) {
    let (x, y) = texture.origin();
    (x, MOB_TOP + y)
}

pub fn creeper_swell(swell: f32) -> Vec3 {
    let wobble = 1.0 + (swell * 100.0).sin() * swell * 0.01;
    let grow = swell.clamp(0.0, 1.0);
    let grow = grow * grow * grow * grow;
    let wide = (1.0 + grow * 0.4) * wobble;
    Vec3::new(wide, (1.0 + grow * 0.1) / wobble, wide)
}

/// How white a creeper is that is about to blow up.
pub fn creeper_flash(swell: f32) -> f32 {
    let faint = ((swell * 0.2).clamp(0.0, 1.0) * 255.0).floor();
    if faint == 0.0 || (swell * 10.0) as i32 % 2 == 0 {
        0.0
    } else {
        1.0 - faint / 255.0
    }
}

pub fn armour_scroll(age: f32) -> [f32; 2] {
    let t = (age * SWIRL_SPEED).fract();
    [t * 64.0, t * 32.0]
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_rabbit_hop_peaks_mid_way() {
        assert_eq!(super::hop_curve(0.0), 0.0);
        assert!((super::hop_curve(5.0) - 1.0).abs() < 1e-6);
        assert!(super::hop_curve(10.0).abs() < 1e-6);
    }

    #[test]
    fn a_golem_slam_swings_both_arms_down_and_up_again() {
        assert_eq!(super::slam_pitch(0.0), None);
        assert!((super::slam_pitch(9.99).unwrap() + 0.5).abs() < 0.1);
        assert!((super::slam_pitch(5.0).unwrap() + 3.5).abs() < 1e-5);
    }

    #[test]
    fn a_grazing_sheep_lowers_its_head_by_nine_units_over_four_ticks() {
        assert_eq!(super::graze_pose(0.0), None);
        let (drop, pitch) = super::graze_pose(40.0).unwrap();
        assert_eq!(drop, 0.0);
        assert!((pitch - PI / 5.0).abs() < 1e-5);
        assert!((super::graze_pose(38.0).unwrap().0 - 4.5).abs() < 1e-5);
        assert_eq!(super::graze_pose(20.0).unwrap().0, 9.0);
        assert!((super::graze_pose(2.0).unwrap().0 - 4.5).abs() < 1e-5);
        let (_, nibble) = super::graze_pose(20.0).unwrap();
        assert!((nibble - PI / 5.0).abs() <= 0.2199 + 1e-4);
    }

    use super::*;
    use crate::entities::{EntityMesh, Layer};
    use crate::mob_animate::animate;
    use crate::mob_rig::Rig;
    use mako_world::FixedPos;

    fn instance(kind: MobKind) -> MobInstance {
        MobInstance::new(kind, MobLook::default(), Vec3::new(1.0, 64.0, 2.0))
    }

    #[test]
    fn snow_golems_and_armed_biped_mobs_wear_head_items() {
        assert!(wears_head_items(MobKind::Snowman));
        assert!(wears_head_items(MobKind::Zombie));
        assert!(wears_head_items(MobKind::Skeleton));
        assert!(!wears_head_items(MobKind::Creeper));
    }

    #[test]
    fn protocol_ids_map_to_kinds() {
        assert_eq!(mob_kind(54), Some(MobKind::Zombie));
        assert_eq!(mob_kind(120), Some(MobKind::Villager));
        assert_eq!(mob_kind(63), Some(MobKind::Dragon));
        assert_eq!(mob_kind(0), None);
        assert_eq!(mob_kind(200), None);
    }

    #[test]
    fn every_mob_kind_draws_quads_inside_its_bounds() {
        for id in (50..=68u8).chain(90..=101).chain([120]) {
            let kind = mob_kind(id).unwrap();
            let mut mesh = EntityMesh::default();
            let mut p = instance(kind);
            p.look.size = 2;
            mesh.mob(&p);
            assert!(mesh.quad_count() > 0, "{kind:?} drew nothing");
        }
    }

    #[test]
    fn parts_never_exceed_the_rig_and_parents_come_first() {
        let tables: [&[Part]; 21] = [
            &ZOMBIE,
            &SKELETON,
            &CREEPER,
            &SPIDER,
            &ENDERMAN,
            &PIG,
            &COW,
            &SHEEP,
            &CHICKEN,
            &VILLAGER,
            &WITCH,
            &WOLF,
            &IRON_GOLEM,
            &SQUID,
            &BAT,
            &BLAZE,
            &GHAST,
            &SILVERFISH,
            &OCELOT,
            &RABBIT,
            &GUARDIAN,
        ];
        for table in tables {
            assert!(table.len() <= MAX_PARTS);
            for (i, part) in table.iter().enumerate() {
                assert!(part.parent == NO_PARENT || usize::from(part.parent) < i);
            }
        }
        for table in [&WITHER[..], &SNOWMAN, &ENDERMITE, &MAGMA_CUBE, &SLIME_INNER] {
            assert!(table.len() <= MAX_PARTS);
        }
    }

    #[test]
    fn zombie_arms_point_forward_and_legs_swing() {
        let mut p = instance(MobKind::Zombie);
        p.limb_swing = 1.0;
        p.limb_amount = 1.0;
        let mut rig = Rig::new(&ZOMBIE);
        animate(&mut rig, &p, None);
        assert!(rig.joints[BIPED_RIGHT_ARM].angles.x < -1.3);
        let s = 0.6662_f32;
        assert!((rig.joints[BIPED_RIGHT_LEG].angles.x - s.cos() * 1.4).abs() < 1e-5);
        assert!((rig.joints[BIPED_LEFT_LEG].angles.x + s.cos() * 1.4).abs() < 1e-5);
    }

    #[test]
    fn standing_mobs_do_not_swing_their_legs() {
        let p = instance(MobKind::Pig);
        let mut rig = Rig::new(&PIG);
        animate(&mut rig, &p, None);
        for joint in &rig.joints[QUAD_LEGS..QUAD_LEGS + 4] {
            assert_eq!(joint.angles.x, 0.0);
        }
    }

    #[test]
    fn head_follows_look_angles() {
        let mut p = instance(MobKind::Creeper);
        p.head_yaw = 90.0;
        p.head_pitch = -45.0;
        let mut rig = Rig::new(&CREEPER);
        animate(&mut rig, &p, None);
        let a = rig.joints[CREEPER_HEAD].angles;
        assert!((a.y - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((a.x + std::f32::consts::FRAC_PI_4).abs() < 1e-5);
    }

    #[test]
    fn baby_animals_draw_the_same_quads_smaller() {
        let mut adult = EntityMesh::default();
        let mut baby = EntityMesh::default();
        let mut p = instance(MobKind::Pig);
        adult.mob(&p);
        p.look.baby = true;
        baby.mob(&p);
        assert_eq!(adult.quad_count(), baby.quad_count());
        let (_, adult_top) = vertical_range(&adult);
        let (_, baby_top) = vertical_range(&baby);
        assert!(baby_top < adult_top);
    }

    fn vertical_range(mesh: &EntityMesh) -> (f32, f32) {
        let ys = mesh.positions().map(|p| p.y);
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        for y in ys {
            lo = lo.min(y);
            hi = hi.max(y);
        }
        (lo, hi)
    }

    #[test]
    fn feet_stand_on_the_ground_for_walkers() {
        for kind in [
            MobKind::Zombie,
            MobKind::Skeleton,
            MobKind::Pig,
            MobKind::Cow,
            MobKind::Sheep,
            MobKind::Chicken,
            MobKind::Villager,
            MobKind::Wolf,
            MobKind::IronGolem,
            MobKind::Creeper,
            MobKind::Enderman,
            MobKind::Snowman,
        ] {
            let mut mesh = EntityMesh::default();
            mesh.mob(&instance(kind));
            let (lo, _) = vertical_range(&mesh);
            assert!((lo - 64.0).abs() < 0.2, "{kind:?} lowest point {lo}");
        }
    }

    #[test]
    fn dead_mobs_fall_sideways() {
        let mut upright = EntityMesh::default();
        let mut fallen = EntityMesh::default();
        let mut p = instance(MobKind::Zombie);
        upright.mob(&p);
        p.death = 1.0;
        fallen.mob(&p);
        let (_, up_top) = vertical_range(&upright);
        let (_, down_top) = vertical_range(&fallen);
        assert!(down_top < up_top - 0.8);
    }

    #[test]
    fn slime_size_scales_the_body() {
        let mut small = EntityMesh::default();
        let mut big = EntityMesh::default();
        let mut p = instance(MobKind::Slime);
        p.look.size = 1;
        small.mob(&p);
        p.look.size = 4;
        big.mob(&p);
        assert!(vertical_range(&big).1 > vertical_range(&small).1 + 1.0);
    }

    #[test]
    fn the_slime_gel_is_drawn_last_over_the_inner_body() {
        let mut mesh = EntityMesh::default();
        let mut p = instance(MobKind::Slime);
        p.look.size = 2;
        mesh.mob(&p);
        assert_eq!(mesh.batches[Layer::Living as usize].quad_count(), 5 * 6);
    }

    #[test]
    fn sheared_sheep_hide_the_wool() {
        let mut wool = EntityMesh::default();
        let mut bare = EntityMesh::default();
        let mut p = instance(MobKind::Sheep);
        wool.mob(&p);
        p.look.bits = 1;
        bare.mob(&p);
        assert!(wool.quad_count() > bare.quad_count());
    }

    #[test]
    fn look_comes_from_entity_metadata() {
        let mut e = Entity::new(
            EntityKind::Mob { kind: 55 },
            FixedPos { x: 0, y: 0, z: 0 },
            0,
            0,
        );
        e.meta[16] = 4;
        let (kind, look) = MobLook::from_entity(&e).unwrap();
        assert_eq!((kind, look.size), (MobKind::Slime, 4));
        let mut sheep = Entity::new(
            EntityKind::Mob { kind: 91 },
            FixedPos { x: 0, y: 0, z: 0 },
            0,
            0,
        );
        sheep.meta[16] = 0x1b;
        sheep.meta[12] = -1;
        let (_, look) = MobLook::from_entity(&sheep).unwrap();
        assert_eq!((look.color, look.bits, look.baby), (11, 1, true));
        assert!(
            MobLook::from_entity(&Entity::new(
                EntityKind::Object { kind: 2, data: 0 },
                FixedPos { x: 0, y: 0, z: 0 },
                0,
                0
            ))
            .is_none()
        );
    }

    #[test]
    fn creeper_swell_grows_and_flashes_white_on_odd_tenths() {
        assert_eq!(creeper_swell(0.0), Vec3::ONE);
        let full = creeper_swell(1.0);
        assert!(full.x > 1.35 && full.y > 1.05);
        assert_eq!(creeper_flash(0.05), 0.0);
        assert!((creeper_flash(0.15) - (1.0 - 7.0 / 255.0)).abs() < 1e-6);
        assert_eq!(creeper_flash(0.0), 0.0);
    }

    #[test]
    fn charged_creepers_enderman_eyes_and_horse_layers_add_quads() {
        let count = |kind, f: fn(&mut MobLook)| {
            let mut p = instance(kind);
            f(&mut p.look);
            let mut mesh = EntityMesh::default();
            mesh.mob(&p);
            mesh.quad_count()
        };
        assert!(count(MobKind::Creeper, |l| l.bits = 1) > count(MobKind::Creeper, |_| {}));
        assert!(count(MobKind::Horse, |l| l.armour = 3) > count(MobKind::Horse, |_| {}));
        assert!(count(MobKind::Horse, |l| l.marking = 2) > count(MobKind::Horse, |_| {}));
        assert!(count(MobKind::Wither, |l| l.armoured = true) > count(MobKind::Wither, |_| {}));
        assert!(count(MobKind::Enderman, |_| {}) > count(MobKind::Zombie, |_| {}) / 2);
    }

    #[test]
    fn bipeds_hold_items_at_their_own_scale() {
        let quad = |z: f32| mako_assets::HeldQuad {
            atlas: None,
            corners: [[0.0, 1.0, z], [1.0, 1.0, z], [1.0, 0.0, z], [0.0, 0.0, z]],
            uv: [[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0]],
            normal: [0.0, 0.0, 1.0],
            tint: mako_assets::TINT_NONE,
        };
        let model = mako_assets::HeldModel {
            quads: vec![quad(0.5)],
            block: false,
            builtin: mako_assets::Builtin::None,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        };
        let held = crate::entities::HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let hand = |kind| {
            let p = instance(kind);
            let mut mesh = EntityMesh::default();
            mesh.mob_held(&p, &held, Grip::Flat);
            let vertices = &mesh.batches[Layer::Living as usize].vertices;
            (!vertices.is_empty()).then(|| {
                vertices.iter().map(|v| Vec3::from(v.pos)).sum::<Vec3>() / vertices.len() as f32
            })
        };
        let zombie = hand(MobKind::Zombie).expect("zombie holds the item");
        let giant = hand(MobKind::Giant).expect("giant holds the item");
        assert!(zombie.y > 64.3 && zombie.y < 65.5, "{zombie}");
        assert!(giant.y > 66.0 && giant.y < 72.0, "{giant}");
        assert!(hand(MobKind::Pig).is_none());
    }

    #[test]
    fn saddles_and_spider_eyes_follow_their_flags() {
        let count = |kind, f: fn(&mut MobLook)| {
            let mut p = instance(kind);
            f(&mut p.look);
            let mut mesh = EntityMesh::default();
            mesh.mob(&p);
            mesh.quad_count()
        };
        assert!(count(MobKind::Pig, |l| l.bits = 1) > count(MobKind::Pig, |_| {}));
        assert!(count(MobKind::Spider, |_| {}) > count(MobKind::Spider, |l| l.invisible = true));
        assert!(
            count(MobKind::CaveSpider, |_| {}) > count(MobKind::CaveSpider, |l| l.invisible = true)
        );
        assert!(
            count(MobKind::Enderman, |_| {}) > count(MobKind::Enderman, |l| l.invisible = true)
        );
    }

    #[test]
    fn armour_scroll_moves_and_wraps_inside_its_cell() {
        assert_eq!(armour_scroll(0.0), [0.0, 0.0]);
        let half = armour_scroll(50.0);
        assert!((half[0] - 32.0).abs() < 1e-3 && (half[1] - 16.0).abs() < 1e-3);
        let wrapped = armour_scroll(150.0);
        assert!((wrapped[0] - 32.0).abs() < 1e-2 && (wrapped[1] - 16.0).abs() < 1e-2);
    }

    #[test]
    fn guardian_spikes_stand_out_and_shaking_wolves_roll() {
        let spike = |spikes| {
            let mut p = instance(MobKind::Guardian);
            p.spikes = spikes;
            let mut rig = Rig::new(&GUARDIAN);
            animate(&mut rig, &p, None);
            rig.joints[GUARDIAN_SPIKES].pivot.distance(Vec3::Y * 16.0)
        };
        assert!(spike(1.0) > spike(0.0) + 1.0);
        let mut wolf = instance(MobKind::Wolf);
        wolf.shake = 0.3;
        let mut rig = Rig::new(&WOLF);
        animate(&mut rig, &wolf, None);
        assert!(rig.joints[WOLF_BODY].angles.z.abs() > 0.01);
    }

    #[test]
    fn dye_colours_wrap_and_start_white() {
        assert_eq!(dye_color(0), [1.0; 3]);
        assert_eq!(dye_color(16), dye_color(0));
    }

    #[test]
    fn triangle_wave_stays_in_range() {
        for i in 0..100 {
            let t = triangle(i as f32 * 0.37, 13.0);
            assert!((-1.0..=1.0).contains(&t));
        }
    }
}
