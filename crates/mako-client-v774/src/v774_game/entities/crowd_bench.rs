use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use mako_assets::{HELD_ATLAS, HeldModel, HeldQuad, HeldSprite, ItemDisplay};
use mako_physics_v774::{BlockPhysicsTable, WorldCollider};
use mako_protocol::v774::configuration::{Registry, RegistryEntry};
use mako_protocol::v774::entities::clientbound::{PlayerInfoEntry, PlayerInfoUpdate};
use mako_render::badge::Badge;
use mako_render::{EntityMesh, LabelStyle};
use mako_world_v774::{BlockRegistry, Column, Dimension, LightSection, Section};

use super::*;
use crate::v774_displays::{DisplayScene, Displays};
use crate::v774_server_hud::{NameTags, TagScene};
use crate::v774_world_letters::WorldLetters;

const KINDS: [&str; 12] = [
    "minecraft:armor_stand",
    "minecraft:text_display",
    "minecraft:player",
    "minecraft:cow",
    "minecraft:sheep",
    "minecraft:pig",
    "minecraft:chicken",
    "minecraft:zombie",
    "minecraft:skeleton",
    "minecraft:creeper",
    "minecraft:spider",
    "minecraft:block_display",
];
const ANIMALS: [i32; 4] = [3, 4, 5, 6];
const MONSTERS: [i32; 4] = [7, 8, 9, 10];
const BLOCK_DISPLAY: i32 = 11;
const ITEMS: [&str; 6] = [
    "minecraft:air",
    "minecraft:diamond_helmet",
    "minecraft:diamond_chestplate",
    "minecraft:diamond_leggings",
    "minecraft:diamond_boots",
    "minecraft:diamond_sword",
];
const BLOCKS: &[u8] = br#"{"minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:stone": {"states": [{"id": 1, "default": true}]}}"#;
const STAND: i32 = 0;
const TEXT: i32 = 1;
const PLAYER: i32 = 2;
const FRAMES: u32 = 300;
const REST: Duration = Duration::from_micros(500);

#[derive(Clone, Copy)]
struct Crowd {
    holograms: i32,
    stands: i32,
    texts: i32,
    players: i32,
    armoured: i32,
    animals: i32,
    monsters: i32,
    displays: i32,
}

fn registry(id: &str, names: &[&str]) -> Registry {
    Registry {
        id: id.into(),
        entries: names
            .iter()
            .map(|name| RegistryEntry {
                id: (*name).into(),
                data: None,
            })
            .collect(),
    }
}

fn text(line: &str) -> Nbt {
    Nbt::String(line.into())
}

fn world_of(crowd: Crowd) -> World {
    let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
    let registries = [
        registry("minecraft:entity_type", &KINDS),
        registry("minecraft:item", &ITEMS),
    ];
    world.registries = mako_world_v774::RegistryLookups::from_registries(&registries, &[])
        .expect("valid registry");
    let kinds: [(&[i32], i32, bool, i32); 8] = [
        (&[STAND], crowd.holograms, true, 0),
        (&[STAND], crowd.stands, false, 1),
        (&[TEXT], crowd.texts, false, 0),
        (&[PLAYER], crowd.players, false, 1),
        (&[PLAYER], crowd.armoured, false, 5),
        (&ANIMALS, crowd.animals, false, 0),
        (&MONSTERS, crowd.monsters, false, 0),
        (&[BLOCK_DISPLAY], crowd.displays, false, 0),
    ];
    for x in -1..=2 {
        for z in -2..=1 {
            world.insert_column(x, z, ground(world.dimension));
        }
    }
    let mut id = 0;
    for (of, count, hologram, worn) in kinds {
        for index in 0..count {
            let kind = of[index as usize % of.len()];
            id += 1;
            world.entities.spawn(&SpawnEntity {
                entity_id: id,
                uuid: id as u128,
                kind,
                position: [
                    4.0 + f64::from(id % 27),
                    64.0,
                    f64::from(id / 27 % 25) - 12.0,
                ],
                velocity: LpVec3([0.0; 3]),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
            let entity = world.entities.get_mut(id).expect("spawned");
            if kind == BLOCK_DISPLAY {
                entity
                    .metadata
                    .insert(display::META_BLOCK_STATE, EntityDataValue::BlockState(1));
                let side = 0.25 + (id % 4) as f32 * 0.25;
                let scale = EntityDataValue::Vector3([side; 3]);
                entity.metadata.insert(display::META_SCALE, scale);
            } else if hologram {
                entity.metadata.insert(0, EntityDataValue::Byte(0x20));
                let name = text("Sharpness V - 500 coins");
                entity
                    .metadata
                    .insert(2, EntityDataValue::OptionalComponent(Some(Box::new(name))));
                entity.metadata.insert(3, EntityDataValue::Boolean(true));
            } else if kind == TEXT {
                let lines = text("Upgrade shop\nRight click to open");
                entity.metadata.insert(
                    display::META_TEXT,
                    EntityDataValue::Component(Box::new(lines)),
                );
            } else {
                for (slot, item_id) in [(5, 1), (4, 2), (3, 3), (2, 4), (0, 5)]
                    .into_iter()
                    .take(worn as usize)
                {
                    let stack = Slot {
                        item_id,
                        count: 1,
                        ..Slot::empty()
                    };
                    entity.equipment.insert(slot, stack);
                }
            }
        }
    }
    world.players.apply_update(&PlayerInfoUpdate {
        actions: 0x01 | 0x08,
        entries: (1..=id)
            .map(|id| PlayerInfoEntry {
                uuid: id as u128,
                name: Some(format!("player{id}")),
                listed: Some(true),
                ..Default::default()
            })
            .collect(),
    });
    world
}

fn cube() -> HeldSprite {
    let mut quads = Vec::new();
    for axis in 0..3 {
        for side in [0.0, 1.0] {
            let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|[a, b]| {
                let mut corner = [0.0; 3];
                corner[axis] = side;
                corner[(axis + 1) % 3] = a;
                corner[(axis + 2) % 3] = b;
                corner
            });
            let mut normal = [0.0; 3];
            normal[axis] = side * 2.0 - 1.0;
            quads.push(HeldQuad {
                corners,
                uv: [[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0]],
                normal,
                tint: 255,
            });
        }
    }
    HeldSprite {
        textures: Default::default(),
        model: HeldModel {
            quads,
            block: true,
            frame_turned: false,
            third_person: ItemDisplay::default(),
            first_person: ItemDisplay::default(),
            head: ItemDisplay::default(),
        },
        special: None,
        first_person_left: None,
        contexts: Box::default(),
        stack_colour: 0xff_ffff,
        more: Vec::new(),
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba: vec![255; (HELD_ATLAS * HELD_ATLAS * 4) as usize],
        },
    }
}

fn ground(dimension: Dimension) -> Column {
    let mut sections = vec![Section::Uniform(0); dimension.sections()];
    sections[7] = Section::Uniform(1);
    Column {
        sections,
        biomes: Vec::new(),
        sky_light: vec![LightSection::Uniform(15); dimension.light_sections()],
        block_light: vec![LightSection::Uniform(0); dimension.light_sections()],
        block_entities: Default::default(),
    }
}

fn fingerprint(mesh: &EntityMeshV774) -> u64 {
    let mut hash = DefaultHasher::new();
    for vertex in mesh.vertices() {
        let floats = [&vertex.pos[..], &vertex.uv[..], &vertex.color[..]];
        for value in floats.into_iter().flatten() {
            value.to_bits().hash(&mut hash);
        }
        vertex.behind.to_bits().hash(&mut hash);
        vertex.hurt.hash(&mut hash);
    }
    hash.finish()
}

struct Rig {
    world: World,
    blocks: BlockRegistry,
    physics: BlockPhysicsTable,
    camera: Camera,
    entities: EntitiesV774Client,
    mesh: EntityMeshV774,
    tags: NameTags,
    displays: Displays,
    letters: WorldLetters,
    labels: EntityMesh,
    label_frame: alongside::LabelFrame,
}

impl Rig {
    fn new(crowd: Crowd, labels: EntityMesh) -> Self {
        let blocks = BlockRegistry::from_blocks_report(BLOCKS).expect("valid report");
        let physics = BlockPhysicsTable::new(&blocks);
        let sheet = Image {
            width: 128,
            height: 128,
            rgba: vec![255; 128 * 128 * 4],
        };
        let mut tags = NameTags::default();
        tags.set_font(&sheet);
        let mut displays = Displays::default();
        displays.set_font(&sheet);
        let mut entities = EntitiesV774Client::default();
        entities.set_view_options(true, DrawRange::new(12, 1.0));
        Self {
            world: world_of(crowd),
            blocks,
            physics,
            camera: Camera::new(Vec3::new(0.0, 66.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0),
            entities,
            mesh: EntityMeshV774::default(),
            tags,
            displays,
            letters: WorldLetters::default(),
            labels,
            label_frame: Default::default(),
        }
    }

    /// One frame as the game builds it, the models and the labels on two cores when `split`.
    fn frame(&mut self, split: bool) -> [Duration; 4] {
        let collider = WorldCollider::new(&self.world, &self.blocks).with_table(&self.physics);
        let center = [0.0, 66.0, 0.0];
        let lang = Default::default();
        let draw_range = DrawRange::new(12, 1.0);
        let scene = EntityScene {
            world: &self.world,
            camera: &self.camera,
            aspect: 16.0 / 9.0,
            dt: 0.001,
            local_id: -1,
            viewer: Viewer::default(),
            render_distance: 12,
            water: Some(collider),
        };
        self.entities
            .prepare_items(&self.world, center, 208.0, &mut |name| {
                Bake::done(name.starts_with("state:").then(cube))
            });
        self.entities
            .prepare_trims(&self.world, center, 208.0, &mut |_| None);
        self.entities
            .prepare_hanging(&self.world, center, 208.0, &mut |_| None);
        self.entities
            .prepare_passive(&self.world, center, 208.0, &mut |_| None);
        let prepared = Instant::now();
        self.entities.advance(&scene);
        self.letters.begin_frame();
        let view = self
            .entities
            .label_view(&self.world, &mut self.label_frame, false);
        let (entities, mesh) = (&mut self.entities, &mut self.mesh);
        let mut filled = Duration::ZERO;
        let (tags, displays) = alongside::run(
            split,
            || {
                let started = Instant::now();
                entities.draw(&scene, mesh);
                filled = started.elapsed();
            },
            || {
                let started = Instant::now();
                self.tags.fill(
                    &TagScene {
                        world: &self.world,
                        motions: &view.motions,
                        camera: &self.camera,
                        fov_y: self.camera.fov_y,
                        aspect: 16.0 / 9.0,
                        local_id: -1,
                        local_name: "viewer",
                        lang: &lang,
                        style: LabelStyle::default(),
                        scale_attribute: None,
                        reach: &|entity, name| view.draw_reach(&self.world, entity, name),
                        lighting: mako_render::Lighting::FULL,
                        badge: &|_| Badge::None,
                        own: None,
                        player_health: None,
                        mob_health: None,
                    },
                    &mut self.letters,
                    &mut self.labels,
                );
                let tagged = Instant::now();
                self.displays.fill(
                    &DisplayScene {
                        world: &self.world,
                        motions: &view.motions,
                        camera: &self.camera,
                        aspect: 16.0 / 9.0,
                        lang: &lang,
                        dt: 0.001,
                        draw_range,
                        light: &|_, _| [1.0; 3],
                    },
                    &mut self.letters,
                    &mut self.labels,
                );
                (tagged - started, tagged.elapsed())
            },
        );
        let done = prepared.elapsed();
        self.letters.take_fresh();
        [filled, tags, displays, done]
    }
}

fn measure(label: &str, crowd: Crowd) {
    if std::env::var("MAKO_CROWD").is_ok_and(|only| !label.starts_with(&only)) {
        return;
    }
    for split in [false, true] {
        let mut rig = Rig::new(crowd, EntityMesh::with_box_instances());
        let mut spent = [Duration::ZERO; 4];
        let mut labels_took = Duration::ZERO;
        let mut split_frames = 0;
        for frame in 0..FRAMES + 20 {
            if frame == 20 {
                spent = [Duration::ZERO; 4];
            }
            // The rest of a frame, long enough for the other core to fall asleep.
            let rest = Instant::now();
            while rest.elapsed() < REST {
                std::hint::spin_loop();
            }
            let entities = rig.world.entities.len();
            let beside = split && alongside::worth_splitting(entities, labels_took);
            split_frames += u32::from(beside);
            let took = rig.frame(beside);
            labels_took = took[1] + took[2];
            for (spent, took) in spent.iter_mut().zip(took) {
                *spent += took;
            }
        }
        let [fill, tags, displays, both] =
            spent.map(|spent| spent.as_secs_f64() * 1e6 / f64::from(FRAMES));
        let cores = if split { "two cores" } else { "one core" };
        println!(
            "crowd {label}, {cores}: models {fill:.0} us, name tags {tags:.0} us, \
             text displays {displays:.0} us, together {both:.0} us, {} quads a frame, \
             {split_frames} frames split, mesh {:016x}",
            rig.mesh.quad_count(),
            fingerprint(&rig.mesh)
        );
    }
}

#[test]
fn a_crowd_built_on_two_cores_is_the_same() {
    let crowd = Crowd {
        holograms: 13,
        stands: 4,
        texts: 30,
        players: 20,
        armoured: 9,
        animals: 8,
        monsters: 8,
        displays: 120,
    };
    let mut one = Rig::new(crowd, EntityMesh::default());
    let mut two = Rig::new(crowd, EntityMesh::default());
    assert!(one.world.entities.len() >= 128);
    for _ in 0..3 {
        one.frame(false);
        two.frame(true);
        assert!(one.mesh.quad_count() > 0 && !one.labels.is_empty());
        assert_eq!(fingerprint(&one.mesh), fingerprint(&two.mesh));
        assert_eq!(format!("{:?}", one.labels), format!("{:?}", two.labels));
    }
}

#[test]
#[ignore = "a measurement, run with --release --ignored --nocapture"]
fn time_a_crowd_of_740_entities() {
    let none = Crowd {
        holograms: 0,
        stands: 0,
        texts: 0,
        players: 0,
        armoured: 0,
        animals: 0,
        monsters: 0,
        displays: 0,
    };
    measure(
        "holograms 740",
        Crowd {
            holograms: 740,
            ..none
        },
    );
    measure(
        "armour stands 740",
        Crowd {
            stands: 740,
            ..none
        },
    );
    measure("text displays 740", Crowd { texts: 740, ..none });
    measure(
        "players 100",
        Crowd {
            players: 100,
            ..none
        },
    );
    measure(
        "armoured players 100",
        Crowd {
            armoured: 100,
            ..none
        },
    );
    measure(
        "animals 160",
        Crowd {
            animals: 160,
            ..none
        },
    );
    measure(
        "monsters 160",
        Crowd {
            monsters: 160,
            ..none
        },
    );
    measure(
        "block displays 420",
        Crowd {
            displays: 420,
            ..none
        },
    );
    measure(
        "lobby 600",
        Crowd {
            displays: 450,
            texts: 90,
            players: 40,
            armoured: 9,
            holograms: 13,
            ..none
        },
    );
    measure(
        "mixed 740",
        Crowd {
            holograms: 400,
            stands: 100,
            texts: 200,
            players: 40,
            ..none
        },
    );
}
