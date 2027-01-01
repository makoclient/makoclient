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

fn measure(label: &str, crowd: Crowd) {
    if std::env::var("MAKO_CROWD").is_ok_and(|only| !label.starts_with(&only)) {
        return;
    }
    let world = world_of(crowd);
    let blocks = BlockRegistry::from_blocks_report(BLOCKS).expect("valid report");
    let physics = BlockPhysicsTable::new(&blocks);
    let collider = WorldCollider::new(&world, &blocks).with_table(&physics);
    let sheet = Image {
        width: 128,
        height: 128,
        rgba: vec![255; 128 * 128 * 4],
    };
    let camera = Camera::new(Vec3::new(0.0, 66.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
    let center = [0.0, 66.0, 0.0];
    let mut entities = EntitiesV774Client::default();
    let mut mesh = EntityMeshV774::default();
    let mut tags = NameTags::default();
    tags.set_font(&sheet);
    let mut displays = Displays::default();
    displays.set_font(&sheet);
    let mut letters = WorldLetters::default();
    let mut labels = EntityMesh::with_box_instances();
    let lang = Default::default();
    let draw_range = DrawRange::new(12, 1.0);
    entities.set_view_options(true, draw_range);
    let mut spent = [Duration::ZERO; 4];
    for frame in 0..FRAMES + 20 {
        if frame == 20 {
            spent = [Duration::ZERO; 4];
        }
        let scene = EntityScene {
            world: &world,
            camera: &camera,
            aspect: 16.0 / 9.0,
            dt: 0.001,
            local_id: -1,
            viewer: Viewer::default(),
            render_distance: 12,
            water: Some(collider),
        };
        let started = Instant::now();
        entities.prepare_items(&world, center, 208.0, &mut |name| {
            Bake::done(name.starts_with("state:").then(cube))
        });
        entities.prepare_trims(&world, center, 208.0, &mut |_| None);
        entities.prepare_hanging(&world, center, 208.0, &mut |_| None);
        entities.prepare_passive(&world, center, 208.0, &mut |_| None);
        let prepared = Instant::now();
        entities.fill(&scene, &mut mesh);
        let filled = Instant::now();
        letters.begin_frame();
        tags.fill(
            &TagScene {
                world: &world,
                motions: &entities.motions,
                camera: &camera,
                fov_y: camera.fov_y,
                aspect: 16.0 / 9.0,
                local_id: -1,
                local_name: "viewer",
                lang: &lang,
                style: LabelStyle::default(),
                scale_attribute: None,
                reach: &|entity, name| entities.draw_reach(&world, entity, name),
                lighting: mako_render::Lighting::FULL,
                badge: &|_| Badge::None,
                own: None,
                player_health: None,
                mob_health: None,
            },
            &mut letters,
            &mut labels,
        );
        let tagged = Instant::now();
        displays.fill(
            &DisplayScene {
                world: &world,
                motions: &entities.motions,
                camera: &camera,
                aspect: 16.0 / 9.0,
                lang: &lang,
                dt: 0.001,
                draw_range,
                light: &|_, _| [1.0; 3],
            },
            &mut letters,
            &mut labels,
        );
        let displayed = Instant::now();
        letters.take_fresh();
        spent[0] += prepared - started;
        spent[1] += filled - prepared;
        spent[2] += tagged - filled;
        spent[3] += displayed - tagged;
    }
    let [prepare, fill, tags, displays] =
        spent.map(|spent| spent.as_secs_f64() * 1e6 / f64::from(FRAMES));
    println!(
        "crowd {label}: prepare {prepare:.0} us, models {fill:.0} us, name tags {tags:.0} us, \
         text displays {displays:.0} us, {} quads a frame, mesh {:016x}",
        mesh.quad_count(),
        fingerprint(&mesh)
    );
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
