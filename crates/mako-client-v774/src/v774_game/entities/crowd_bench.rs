use std::time::{Duration, Instant};

use mako_protocol::v774::configuration::{Registry, RegistryEntry};
use mako_protocol::v774::entities::clientbound::{PlayerInfoEntry, PlayerInfoUpdate};
use mako_render::badge::Badge;
use mako_render::{EntityMesh, LabelStyle};

use super::*;
use crate::v774_displays::{DisplayScene, Displays};
use crate::v774_server_hud::{NameTags, TagScene};
use crate::v774_world_letters::WorldLetters;

const KINDS: [&str; 3] = [
    "minecraft:armor_stand",
    "minecraft:text_display",
    "minecraft:player",
];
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
        registry(
            "minecraft:item",
            &["minecraft:air", "minecraft:diamond_helmet"],
        ),
    ];
    world.registries = mako_world_v774::RegistryLookups::from_registries(&registries, &[])
        .expect("valid registry");
    let kinds = [
        (STAND, crowd.holograms, true),
        (STAND, crowd.stands, false),
        (TEXT, crowd.texts, false),
        (PLAYER, crowd.players, false),
    ];
    let mut id = 0;
    for (kind, count, hologram) in kinds {
        for _ in 0..count {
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
            if hologram {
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
                entity.equipment.insert(
                    5,
                    Slot {
                        item_id: 1,
                        count: 1,
                        ..Slot::empty()
                    },
                );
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

fn measure(label: &str, crowd: Crowd) {
    let world = world_of(crowd);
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
            water: None,
        };
        let started = Instant::now();
        entities.prepare_items(&world, center, 208.0, &mut |_| Bake::done(None));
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
         text displays {displays:.0} us, {} quads a frame",
        mesh.quad_count()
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
        "mixed 740",
        Crowd {
            holograms: 400,
            stands: 100,
            texts: 200,
            players: 40,
        },
    );
}
