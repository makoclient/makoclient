use divan::Bencher;
use divan::black_box;
use glam::Vec3;
use mako_render::player_model::PlayerPose;
use mako_render::{
    ARMOUR_SLOTS, Armour, EntityMesh, MobCrowd, MobDraw, MobInstance, MobKind, MobLook,
    PlayerExtras, PlayerInstance,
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
        }); ARMOUR_SLOTS],
        extras: PlayerExtras::default(),
    }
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
