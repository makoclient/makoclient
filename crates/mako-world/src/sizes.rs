use crate::OBJECT_ARMOR_STAND;
use crate::hanging::{OBJECT_LEASH_KNOT, PAINTING_PIXELS};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntitySize {
    pub width: f32,
    pub height: f32,
    pub border: f32,
    pub targetable: bool,
    pub fixed: bool,
}

const BORDER: f32 = 0.1;

const fn solid(width: f32, height: f32, fixed: bool) -> Option<EntitySize> {
    Some(EntitySize {
        width,
        height,
        border: BORDER,
        targetable: true,
        fixed,
    })
}

const fn passive(width: f32, height: f32) -> Option<EntitySize> {
    Some(EntitySize {
        width,
        height,
        border: BORDER,
        targetable: false,
        fixed: true,
    })
}

const fn inert(width: f32, border: f32) -> Option<EntitySize> {
    Some(EntitySize {
        width,
        height: width,
        border,
        targetable: false,
        fixed: true,
    })
}

const fn fireball(width: f32) -> Option<EntitySize> {
    Some(EntitySize {
        width,
        height: width,
        border: 1.0,
        targetable: true,
        fixed: true,
    })
}

const fn build_mobs() -> [Option<EntitySize>; 256] {
    let mut t = [None; 256];
    t[50] = solid(0.6, 1.8, true);
    t[51] = solid(0.6, 1.8, false);
    t[52] = solid(1.4, 0.9, true);
    t[53] = solid(0.6f32 * 6.0, 1.8f32 * 6.0, true);
    t[54] = solid(0.6, 1.95, false);
    t[55] = solid(0.51000005, 0.51000005, false);
    t[56] = solid(4.0, 4.0, true);
    t[57] = solid(0.6, 1.95, false);
    t[58] = solid(0.6, 2.9, true);
    t[59] = solid(0.7, 0.5, true);
    t[60] = solid(0.4, 0.3, true);
    t[61] = solid(0.6, 1.8, true);
    t[62] = solid(0.51000005, 0.51000005, false);
    t[63] = passive(16.0, 8.0);
    t[64] = solid(0.9, 3.5, true);
    t[65] = solid(0.5, 0.9, true);
    t[66] = solid(0.6, 1.95, true);
    t[67] = solid(0.4, 0.3, true);
    t[68] = solid(0.85, 0.85, false);
    t[90] = solid(0.9, 0.9, false);
    t[91] = solid(0.9, 1.3, false);
    t[92] = solid(0.9, 1.3, false);
    t[93] = solid(0.4, 0.7, false);
    t[94] = solid(0.95, 0.95, true);
    t[95] = solid(0.6, 0.8, false);
    t[96] = solid(0.9, 1.3, false);
    t[97] = solid(0.7, 1.9, true);
    t[98] = solid(0.6, 0.7, false);
    t[99] = solid(1.4, 2.9, true);
    t[100] = solid(1.4, 1.6, false);
    t[101] = solid(0.6, 0.7, false);
    t[120] = solid(0.6, 1.8, false);
    t
}

const fn build_objects() -> [Option<EntitySize>; 256] {
    let mut t = [None; 256];
    t[1] = solid(1.5, 0.6, true);
    t[2] = passive(0.25, 0.25);
    t[10] = solid(0.98, 0.7, true);
    t[50] = passive(0.98, 0.98);
    t[51] = solid(2.0, 2.0, true);
    t[70] = solid(0.98, 0.98, true);
    t[71] = solid(0.5, 0.5, true);
    t[77] = solid(0.5, 0.5, true);
    t[60] = passive(0.5, 0.5);
    t[61] = passive(0.25, 0.25);
    t[62] = passive(0.25, 0.25);
    t[63] = fireball(1.0);
    t[64] = inert(0.3125, 1.0);
    t[65] = passive(0.25, 0.25);
    t[66] = inert(0.3125, 1.0);
    t[75] = passive(0.25, 0.25);
    t[78] = solid(0.5, 1.975, false);
    t
}

static MOBS: [Option<EntitySize>; 256] = build_mobs();
static OBJECTS: [Option<EntitySize>; 256] = build_objects();

pub fn mob_size(kind: u8) -> Option<EntitySize> {
    MOBS[usize::from(kind)]
}

pub fn object_size(kind: u8) -> Option<EntitySize> {
    OBJECTS[usize::from(kind)]
}

const SLIME_SIZE_META: usize = 16;
const SKELETON_TYPE_META: usize = 13;
const ARMOR_STAND_FLAGS_META: usize = 10;
const ARMOR_STAND_SMALL: i32 = 1;
const ARMOR_STAND_MARKER: i32 = 16;
const WITHER_SKELETON: i32 = 1;
const MOB_SKELETON: u8 = 51;
const MOB_SLIME: u8 = 55;
const MOB_MAGMA_CUBE: u8 = 62;
const MOB_GUARDIAN: u8 = 68;
const GUARDIAN_FLAGS_META: usize = 16;
const GUARDIAN_ELDER: i32 = 4;
const ELDER_SCALE: f32 = 2.35;

fn scaled(size: EntitySize, width: f32, height: f32) -> EntitySize {
    EntitySize {
        width,
        height,
        ..size
    }
}

pub const ENTITY_RENDER_RANGE: f32 = 64.0;
const PLAYER_RENDER_WEIGHT: f32 = 10.0;
const ITEM_FRAME_RENDER_RANGE: f32 = 1024.0;
const OBJECT_BOBBER: u8 = 90;

// Box and render distance weight of objects whose range the real client was measured for.
fn object_render_box(kind: u8) -> Option<(f32, f32, f32)> {
    let (width, height, weight) = match kind {
        1 => (1.5, 0.6, 1.0),
        2 => (0.25, 0.25, 1.0),
        10 => (0.98, 0.7, 1.0),
        50 | 70 => (0.98, 0.98, 1.0),
        51 => (2.0, 2.0, 1.0),
        60 => (0.5, 0.5, 10.0),
        61 | 62 | 65 | 72 | 73 | 75 | 76 => (0.25, 0.25, 4.0),
        63 => (1.0, 1.0, 4.0),
        64 | 66 => (0.3125, 0.3125, 4.0),
        OBJECT_LEASH_KNOT => (0.5, 0.5, 1.0),
        OBJECT_BOBBER => (0.25, 0.25, 4.0),
        OBJECT_ARMOR_STAND => (0.5, 1.975, 4.0),
        _ => return None,
    };
    Some((width, height, weight))
}

impl crate::Entity {
    pub fn render_range(&self) -> Option<f32> {
        let (width, height, weight) = match self.kind {
            crate::EntityKind::Object {
                kind: crate::OBJECT_ITEM_FRAME,
                ..
            } => return Some(ITEM_FRAME_RENDER_RANGE),
            crate::EntityKind::Painting { motive, .. } => {
                let (width, height) = *PAINTING_PIXELS.get(usize::from(motive))?;
                let edges = (width + height) as f32 / 16.0 + 1.0 / 16.0;
                return Some(edges / 3.0 * ENTITY_RENDER_RANGE);
            }
            crate::EntityKind::XpOrb { .. } => (0.5, 0.5, 1.0),
            crate::EntityKind::Mob { kind } => {
                let size = self.mob_box(kind)?;
                (size.width, size.height, 1.0)
            }
            crate::EntityKind::Player { .. } => (0.6, 1.8, PLAYER_RENDER_WEIGHT),
            crate::EntityKind::Object { kind, .. } => {
                let (width, height, weight) = object_render_box(kind)?;
                if kind == OBJECT_ARMOR_STAND {
                    let tall = self.stand_height()?;
                    (width * tall / height, tall, weight)
                } else {
                    (width, height, weight)
                }
            }
        };
        let average_edge = (width + height + width) / 3.0;
        Some(average_edge * ENTITY_RENDER_RANGE * weight)
    }

    /// None for a marker, which has no size.
    pub(crate) fn stand_height(&self) -> Option<f32> {
        let flags = self.meta_int(ARMOR_STAND_FLAGS_META);
        if flags & ARMOR_STAND_MARKER != 0 {
            None
        } else if flags & ARMOR_STAND_SMALL != 0 {
            Some(0.9875)
        } else {
            Some(1.975)
        }
    }

    pub(crate) fn mob_box(&self, kind: u8) -> Option<EntitySize> {
        let base = mob_size(kind)?;
        let size = match kind {
            MOB_SLIME | MOB_MAGMA_CUBE => {
                let side = base.width * self.meta_int(SLIME_SIZE_META).clamp(1, 127) as f32;
                scaled(base, side, side)
            }
            MOB_SKELETON if self.meta_int(SKELETON_TYPE_META) == WITHER_SKELETON => {
                scaled(base, 0.72, 2.535)
            }
            MOB_GUARDIAN if self.meta_int(GUARDIAN_FLAGS_META) & GUARDIAN_ELDER != 0 => {
                scaled(base, base.width * ELDER_SCALE, base.height * ELDER_SCALE)
            }
            _ => base,
        };
        if self.is_baby() {
            Some(scaled(size, size.width * 0.5, size.height * 0.5))
        } else {
            Some(size)
        }
    }

    pub fn target_size(&self) -> Option<EntitySize> {
        match self.kind {
            crate::EntityKind::Player { .. } | crate::EntityKind::XpOrb { .. } => None,
            crate::EntityKind::Painting { .. } => Some(EntitySize {
                width: 0.5,
                height: 0.5,
                border: BORDER,
                targetable: true,
                fixed: true,
            }),
            crate::EntityKind::Mob { kind } => self.mob_box(kind).filter(|s| s.targetable),
            crate::EntityKind::Object { kind, .. } => {
                let base = object_size(kind).filter(|s| s.targetable)?;
                if kind != OBJECT_ARMOR_STAND {
                    return Some(base);
                }
                let flags = self.meta_int(ARMOR_STAND_FLAGS_META);
                if flags & ARMOR_STAND_MARKER != 0 {
                    None
                } else if flags & ARMOR_STAND_SMALL != 0 {
                    Some(scaled(base, 0.25, 0.9875))
                } else {
                    Some(base)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Entity, EntityKind, FixedPos};

    fn entity(kind: EntityKind) -> Entity {
        Entity::new(kind, FixedPos { x: 0, y: 0, z: 0 }, 0, 0)
    }

    fn mob(kind: u8) -> Entity {
        entity(EntityKind::Mob { kind })
    }

    fn with_meta(mut entity: Entity, index: usize, value: i32) -> Entity {
        entity.meta[index] = value;
        entity
    }

    #[test]
    fn ender_dragon_body_is_16_by_8_and_not_targetable() {
        let dragon = super::mob_size(63).unwrap();
        assert_eq!((dragon.width, dragon.height), (16.0, 8.0));
        assert!(!dragon.targetable);
        assert!(mob(63).target_size().is_none());
    }

    #[test]
    fn mobs_render_within_64_times_their_average_edge() {
        let zombie = entity(EntityKind::Mob { kind: 54 });
        let size = super::mob_size(54).unwrap();
        let expected = (size.width * 2.0 + size.height) / 3.0 * 64.0;
        assert_eq!(zombie.render_range(), Some(expected));
        assert!(expected > 60.0 && expected < 75.0, "{expected}");
        let mut baby = entity(EntityKind::Mob { kind: 54 });
        baby.meta[12] = 1;
        assert!(baby.is_baby());
        assert_eq!(baby.render_range(), Some(expected * 0.5));
        let mut slime = entity(EntityKind::Mob { kind: 55 });
        let one = slime.render_range().unwrap();
        slime.meta[16] = 4;
        assert!((slime.render_range().unwrap() - one * 4.0).abs() < 1e-3);
        let ghast = entity(EntityKind::Mob { kind: 56 }).render_range().unwrap();
        assert!(ghast > 200.0, "{ghast}");
    }

    #[test]
    fn ranges_match_the_real_client() {
        let mobs = [
            ("Creeper", 50),
            ("Skeleton", 51),
            ("Spider", 52),
            ("Giant", 53),
            ("Zombie", 54),
            ("Ghast", 56),
            ("PigZombie", 57),
            ("Enderman", 58),
            ("CaveSpider", 59),
            ("Silverfish", 60),
            ("Blaze", 61),
            ("WitherBoss", 64),
            ("Bat", 65),
            ("Witch", 66),
            ("Endermite", 67),
            ("Guardian", 68),
            ("Pig", 90),
            ("Sheep", 91),
            ("Cow", 92),
            ("Chicken", 93),
            ("Squid", 94),
            ("Wolf", 95),
            ("MushroomCow", 96),
            ("SnowMan", 97),
            ("Ozelot", 98),
            ("VillagerGolem", 99),
            ("EntityHorse", 100),
            ("Rabbit", 101),
            ("Villager", 120),
        ];
        let objects = [
            ("Boat", 1),
            ("Item", 2),
            ("MinecartRideable", 10),
            ("PrimedTnt", 50),
            ("EnderCrystal", 51),
            ("Arrow", 60),
            ("Snowball", 61),
            ("ThrownEgg", 62),
            ("Fireball", 63),
            ("SmallFireball", 64),
            ("ThrownEnderpearl", 65),
            ("WitherSkull", 66),
            ("EyeOfEnderSignal", 72),
            ("ThrownPotion", 73),
            ("ThrownExpBottle", 75),
            ("FireworksRocketEntity", 76),
            ("LeashKnot", 77),
            ("ArmorStand", 78),
        ];
        let mut cases: Vec<(String, Entity)> = Vec::new();
        cases.extend(mobs.map(|(name, kind)| (name.to_owned(), mob(kind))));
        cases.extend(objects.map(|(name, kind)| {
            (
                name.to_owned(),
                entity(EntityKind::Object { kind, data: 0 }),
            )
        }));
        cases.push(("Player".to_owned(), entity(EntityKind::Player { uuid: 1 })));
        cases.push(("Zombie.baby".to_owned(), with_meta(mob(54), 12, 1)));
        cases.push(("Pig.baby".to_owned(), with_meta(mob(90), 12, -1)));
        cases.push(("Skeleton.wither".to_owned(), with_meta(mob(51), 13, 1)));
        cases.push(("Guardian.elder".to_owned(), with_meta(mob(68), 16, 4)));
        for size in [1, 2, 4] {
            cases.push((format!("Slime.{size}"), with_meta(mob(55), 16, size)));
            cases.push((format!("LavaSlime.{size}"), with_meta(mob(62), 16, size)));
        }
        let object = |kind| entity(EntityKind::Object { kind, data: 0 });
        cases.push((
            "XPOrb.network".to_owned(),
            entity(EntityKind::XpOrb { count: 5 }),
        ));
        cases.push(("FallingSand.network".to_owned(), object(70)));
        cases.push(("FishingBobber.world".to_owned(), object(90)));
        for (direction, facing) in ["south", "west", "north", "east"].into_iter().enumerate() {
            cases.push((format!("ItemFrame.{facing}"), object(71)));
            for name in [
                "Kebab", "Pool", "Wanderer", "Fighters", "Pointer", "Skeleton",
            ] {
                let motive = crate::painting_motive(name).unwrap();
                let painting = EntityKind::Painting {
                    motive,
                    direction: direction as u8,
                };
                cases.push((format!("Painting.{name}.{facing}"), entity(painting)));
            }
        }
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/render-range-189.json")).unwrap();
        let rows = fixture.as_array().unwrap();
        for (name, entity) in cases {
            let row = rows
                .iter()
                .find(|row| row["name"] == name.as_str())
                .unwrap();
            let want = row["range"].as_f64().unwrap() as f32;
            let got = entity.render_range().unwrap();
            assert!((got - want).abs() < 1e-3, "{name}: {got} != {want}");
        }
    }

    #[test]
    fn players_and_objects_use_the_ranges_of_the_real_client() {
        let range = |kind| entity(kind).render_range();
        let near = |kind, want: f32| {
            let got = range(kind).unwrap();
            assert!((got - want).abs() < 1e-3, "{kind:?}: {got} != {want}");
        };
        near(EntityKind::Player { uuid: 1 }, 640.0);
        near(EntityKind::Object { kind: 2, data: 0 }, 16.0);
        near(EntityKind::Object { kind: 60, data: 0 }, 320.0);
        near(EntityKind::Object { kind: 61, data: 0 }, 64.0);
        near(EntityKind::Object { kind: 63, data: 0 }, 256.0);
        near(EntityKind::Object { kind: 66, data: 0 }, 80.0);
        near(EntityKind::Object { kind: 10, data: 0 }, 56.746_67);
        near(EntityKind::Object { kind: 1, data: 0 }, 76.8);
        near(EntityKind::Object { kind: 78, data: 0 }, 253.866_67);
        near(EntityKind::Object { kind: 70, data: 0 }, 62.72);
        near(EntityKind::Object { kind: 71, data: 0 }, 1024.0);
        near(EntityKind::Object { kind: 90, data: 0 }, 64.0);
        near(EntityKind::XpOrb { count: 1 }, 32.0);
        near(
            EntityKind::Painting {
                motive: 0,
                direction: 2,
            },
            44.0,
        );
    }

    #[test]
    fn every_hostile_and_passive_mob_can_be_targeted() {
        for kind in [
            50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 64, 65, 66, 67, 68, 90, 91, 92, 93,
            94, 95, 96, 97, 98, 99, 100, 101, 120,
        ] {
            assert!(mob(kind).target_size().is_some(), "mob {kind}");
        }
        assert!(mob(255).target_size().is_none());
    }

    #[test]
    fn babies_are_half_size() {
        let adult = mob(92).target_size().unwrap();
        let baby = with_meta(mob(92), 12, -24000).target_size().unwrap();
        assert_eq!(baby.width, adult.width * 0.5);
        assert_eq!(baby.height, adult.height * 0.5);
        let zombie = mob(54).target_size().unwrap();
        let child = with_meta(mob(54), 12, 1).target_size().unwrap();
        assert_eq!(child.height, zombie.height * 0.5);
    }

    #[test]
    fn slimes_scale_with_their_size_and_wither_skeletons_are_taller() {
        let slime = with_meta(mob(55), 16, 4).target_size().unwrap();
        assert_eq!(slime.width, 0.51000005f32 * 4.0);
        assert_eq!(slime.height, slime.width);
        let skeleton = mob(51).target_size().unwrap();
        let wither = with_meta(mob(51), 13, 1).target_size().unwrap();
        assert_eq!(skeleton.height, 1.8);
        assert_eq!(wither.height, 2.535);
    }

    #[test]
    fn elder_guardians_are_two_point_three_five_times_larger() {
        let guardian = mob(68).target_size().unwrap();
        let elder = with_meta(mob(68), 16, 4).target_size().unwrap();
        assert_eq!(guardian.width, 0.85);
        assert_eq!(elder.width, 0.85f32 * 2.35f32);
        assert_eq!(elder.height, 0.85f32 * 2.35f32);
        assert_eq!(with_meta(mob(68), 16, 2).target_size().unwrap(), guardian);
    }

    #[test]
    fn objects_follow_the_collidable_rules() {
        let object = |kind| entity(EntityKind::Object { kind, data: 0 });
        assert!(object(1).target_size().is_some());
        assert!(object(10).target_size().is_some());
        assert!(object(2).target_size().is_none());
        assert!(object(60).target_size().is_none());
        assert!(object(50).target_size().is_none());
        assert!(object(78).target_size().is_some());
        assert_eq!(object(70).target_size().unwrap().width, 0.98);
        assert!(object(71).target_size().is_some());
        assert!(object(77).target_size().is_some());
        assert!(
            entity(EntityKind::Painting {
                motive: 0,
                direction: 0
            })
            .target_size()
            .is_some()
        );
        assert_eq!(
            with_meta(object(78), 10, 1).target_size().unwrap().height,
            0.9875
        );
        assert!(with_meta(object(78), 10, 16).target_size().is_none());
        assert!(
            entity(EntityKind::Player { uuid: 1 })
                .target_size()
                .is_none()
        );
    }
}
