use std::sync::Arc;

use divan::Bencher;
use divan::black_box;
use glam::{Mat4, Vec3};
use mako_assets::{HeldModel, HeldQuad, TINT_NONE};
use mako_render::player_model::PlayerPose;
use mako_render::v774::mob_models::{MAX_PARTS, MobPose, mob_model};
use mako_render::v774::{EntityMeshV774, Wearer, body_parts};
use mako_render::{
    ARMOUR_SLOTS, Animation, Armour, Attach, CosmeticModel, EntityMesh, HeldItem, MobCrowd,
    MobDraw, MobInstance, MobKind, MobLook, PlayerDraw, PlayerInstance, WornModel,
};
use mako_world::{SKIN_PARTS_ALL, SkinModel};

fn main() {
    divan::main();
}

fn sheep(i: usize) -> MobInstance {
    let look = MobLook {
        color: (i % 16) as u8,
        ..MobLook::default()
    };
    let at = Vec3::new((i % 40) as f32, 64.0, (i / 40) as f32);
    let mut p = MobInstance::new(MobKind::Sheep, look, at);
    p.body_yaw = i as f32 * 37.0;
    p.head_yaw = p.body_yaw + 10.0;
    p.head_pitch = 5.0;
    p.limb_swing = i as f32 * 0.3;
    p.limb_amount = 0.5;
    p.age = i as f32;
    p
}

fn player(i: usize) -> PlayerInstance {
    PlayerInstance {
        position: Vec3::new((i % 20) as f32, 64.0, (i / 20) as f32),
        body_yaw: i as f32 * 37.0,
        pose: PlayerPose {
            limb_swing: i as f32 * 0.3,
            limb_amount: 0.5,
            ..PlayerPose::default()
        },
        model: SkinModel::Classic,
        textured: true,
        hurt: false,
        death: 0.0,
        skin: None,
        cape: None,
        layers: SKIN_PARTS_ALL,
        local: false,
        armour: [Some(Armour {
            material: 4,
            dye: None,
            enchanted: false,
            texture: None,
        }); ARMOUR_SLOTS],
    }
}

/// As many quads as an extruded 16 pixel sword: front, back and its edge pixels.
fn sword() -> HeldModel {
    let quads = (0..66)
        .map(|i| {
            let x = (i % 16) as f32 / 16.0;
            let normals = [Vec3::Z, Vec3::NEG_Z, Vec3::X, Vec3::NEG_X, Vec3::Y];
            HeldQuad {
                corners: [[x, 1.0, 0.5], [1.0, 1.0, 0.5], [1.0, x, 0.5], [x, x, 0.5]],
                uv: [[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0]],
                normal: normals[i % normals.len()].to_array(),
                tint: TINT_NONE,
            }
        })
        .collect();
    HeldModel {
        quads,
        block: false,
        frame_turned: false,
        third_person: Default::default(),
        first_person: Default::default(),
        head: Default::default(),
    }
}

fn held(model: &HeldModel, enchanted: bool) -> HeldItem<'_> {
    HeldItem {
        model,
        enchanted,
        uv_shift: [0.0; 2],
        skull_skin: None,
        tints: [[1.0; 4]; 5],
    }
}

fn enchanted(mut player: PlayerInstance) -> PlayerInstance {
    for piece in player.armour.iter_mut().flatten() {
        piece.enchanted = true;
    }
    player
}

#[divan::bench(args = [16, 50, 200])]
fn armed_players_one_thread(bencher: Bencher, count: usize) {
    let model = sword();
    let sword = held(&model, false);
    let crowd: Vec<PlayerInstance> = (0..count).map(player).collect();
    let mut mesh = EntityMesh::with_box_instances();
    bencher.bench_local(|| {
        mesh.clear();
        for p in black_box(&crowd) {
            mesh.player_held(p, Some(&sword));
        }
        black_box(mesh.quad_count())
    });
}

#[divan::bench(args = [16, 50, 200])]
fn enchanted_players_one_thread(bencher: Bencher, count: usize) {
    let model = sword();
    let sword = held(&model, true);
    let crowd: Vec<PlayerInstance> = (0..count).map(|i| enchanted(player(i))).collect();
    let mut mesh = EntityMesh::with_box_instances();
    bencher.bench_local(|| {
        mesh.clear();
        for p in black_box(&crowd) {
            mesh.player_held(p, Some(&sword));
        }
        black_box(mesh.quad_count())
    });
}

/// As the game builds them: 24 or more players go to the mob threads.
#[divan::bench(args = [16, 50, 200])]
fn armed_players_as_in_game(bencher: Bencher, count: usize) {
    let model = sword();
    players_as_in_game(
        bencher,
        held(&model, false),
        (0..count).map(player).collect(),
    );
}

#[divan::bench(args = [16, 50, 200])]
fn enchanted_players_as_in_game(bencher: Bencher, count: usize) {
    let model = sword();
    let crowd = (0..count).map(|i| enchanted(player(i))).collect();
    players_as_in_game(bencher, held(&model, true), crowd);
}

fn players_as_in_game(bencher: Bencher, sword: HeldItem<'_>, players: Vec<PlayerInstance>) {
    let draws: Vec<PlayerDraw> = players
        .into_iter()
        .map(|p| PlayerDraw {
            held: Some(sword),
            ..PlayerDraw::new(p)
        })
        .collect();
    let mut mesh = EntityMesh::with_box_instances();
    let mut crowd = MobCrowd::default();
    bencher.bench_local(|| {
        mesh.clear();
        crowd.draw_players(&mut mesh, black_box(&draws));
        black_box(mesh.quad_count())
    });
}

#[divan::bench(args = [10, 100, 1000])]
fn sheep_one_thread(bencher: Bencher, count: usize) {
    let flock: Vec<MobInstance> = (0..count).map(sheep).collect();
    let mut mesh = EntityMesh::with_box_instances();
    bencher.bench_local(|| {
        mesh.clear();
        for p in black_box(&flock) {
            mesh.mob(p);
        }
        black_box(mesh.quad_count())
    });
}

/// As the game builds them: a crowd of 64 or more goes to the mob threads.
#[divan::bench(args = [10, 100, 1000])]
fn sheep_as_in_game(bencher: Bencher, count: usize) {
    let flock: Vec<MobDraw> = (0..count).map(|i| MobDraw::new(sheep(i))).collect();
    let mut mesh = EntityMesh::with_box_instances();
    let mut crowd = MobCrowd::default();
    bencher.bench_local(|| {
        mesh.clear();
        crowd.draw(&mut mesh, black_box(&flock));
        black_box(mesh.quad_count())
    });
}

#[divan::bench]
fn armoured_players_200(bencher: Bencher) {
    let crowd: Vec<PlayerInstance> = (0..200).map(player).collect();
    let mut mesh = EntityMesh::with_box_instances();
    bencher.bench_local(|| {
        mesh.clear();
        for p in black_box(&crowd) {
            mesh.player(p);
        }
        black_box(mesh.quad_count())
    });
}

/// A made-up hat: a stack of 16 boxes.
fn hat(moving: bool) -> WornModel {
    let boxes: Vec<String> = (0..16)
        .map(|y| {
            format!(
                r#"{{"origin":[-4,{},-4],"size":[8,1,8],"uv":[0,0]}}"#,
                32 + y
            )
        })
        .collect();
    let file = format!(
        r#"{{"format_version":"1.12.0","minecraft:geometry":[{{"description":{{"identifier":"geometry.t","texture_width":32,"texture_height":32}},"bones":[{{"name":"hat","cubes":[{}]}}]}}]}}"#,
        boxes.join(",")
    );
    let mut model = CosmeticModel::parse(file.as_bytes(), Attach::Head, (32, 32))
        .unwrap_or_else(|error| panic!("the hat of the benchmark: {error}"));
    if moving {
        model.animate_by_default(Animation::HALO);
    }
    WornModel {
        model: Arc::new(model),
        texture: 0,
        over_armour: false,
        replaces_helmet: true,
        phase: 0.3,
    }
}

/// The bodies of 1.21.11 players, with what `hat` adds to each.
fn players_1211(bencher: Bencher, count: usize, hat: Option<&WornModel>) {
    let body = mob_model("minecraft:player").unwrap_or_else(|| panic!("no player model"));
    let mut mesh = EntityMeshV774::default();
    let (mut quads, mut hat_quads) = (Vec::new(), Vec::new());
    bencher.bench_local(|| {
        mesh.clear();
        for i in 0..black_box(count) {
            let pose = MobPose {
                position: Vec3::new((i % 20) as f32, 64.0, (i / 20) as f32),
                body_yaw: i as f32 * 37.0,
                ..MobPose::default()
            };
            let mut mats = [Mat4::IDENTITY; MAX_PARTS];
            quads.clear();
            body.quads_and_parts(&pose, &mut quads, &mut mats);
            mesh.push(&quads, false, 0, body.tex_size, 1.0, false);
            if let Some(hat) = hat {
                let wearer = Wearer {
                    parts: body_parts(body, &mats, Mat4::IDENTITY),
                    brightness: 1.0,
                    eye: Vec3::new(0.0, 66.0, -5.0),
                };
                mesh.toggle_worn();
                mesh.push_cosmetic(hat, &wearer, 100, &mut hat_quads);
                mesh.toggle_worn();
            }
        }
        black_box(mesh.quad_count())
    });
}

#[divan::bench(args = [16, 50, 200])]
fn players_1211_bare(bencher: Bencher, count: usize) {
    players_1211(bencher, count, None);
}

#[divan::bench(args = [16, 50, 200])]
fn players_1211_with_hats(bencher: Bencher, count: usize) {
    players_1211(bencher, count, Some(&hat(false)));
}

#[divan::bench(args = [16, 50, 200])]
fn players_1211_with_moving_hats(bencher: Bencher, count: usize) {
    players_1211(bencher, count, Some(&hat(true)));
}
