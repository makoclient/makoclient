use glam::{Mat4, Vec3};
use mako_assets::ItemDisplay;
use mako_render::Camera;
use mako_render::first_person::{
    Bobbing, HandPose, HandUse, camera_bob, hand_projection, hand_projection_fov, view_roll,
};
use mako_render::player_model::display_matrix;

const MAP_AND_CAMERA_TRACE: &str = include_str!("../traces/1.8.9-hand/map_and_camera.txt");

const TRACES: [(f32, &str); 2] = [
    (
        1280.0 / 720.0,
        include_str!("../traces/1.8.9-hand/1280x720.txt"),
    ),
    (
        2560.0 / 1369.0,
        include_str!("../traces/1.8.9-hand/2560x1369.txt"),
    ),
];

fn hand_pose(case: &str) -> HandPose {
    HandPose {
        bobbing: if case == "bob" {
            Bobbing {
                walked: 0.31,
                amount: 0.08,
                tilt: 0.0,
            }
        } else {
            Bobbing::default()
        },
        sway: if case == "sway" {
            [10.0, -20.0]
        } else {
            [0.0; 2]
        },
        lowered: if case == "equip" { 0.25 } else { 0.0 },
        swing: if matches!(case, "swing" | "block-hit") {
            0.35
        } else {
            0.0
        },
        using: match case {
            "block" | "block-hit" => HandUse::Block,
            "draw" => HandUse::Bow { drawn: 14.0 },
            "eat" | "drink" => HandUse::Eat {
                remaining: 12.0,
                total: 32.0,
            },
            _ => HandUse::None,
        },
        ..HandPose::default()
    }
}

#[test]
fn first_person_matrices_match_the_java_client() {
    let generated = ItemDisplay {
        rotation: [0.0, -135.0, 25.0],
        translation: [0.0, 0.25, 0.125],
        scale: [1.7; 3],
    };
    for (aspect, trace) in TRACES {
        for line in trace.lines() {
            let mut fields = line.split_ascii_whitespace();
            let case = fields.next().unwrap();
            let expected: [f32; 19] =
                std::array::from_fn(|_| fields.next().unwrap().parse().unwrap());
            assert!(fields.next().is_none(), "{case} has extra matrix elements");
            let pose = hand_pose(case);
            let model = match case {
                "empty" => pose.arm(),
                "stone" => pose.item() * display_matrix(&ItemDisplay::default()),
                _ => pose.item() * display_matrix(&generated),
            };
            let projection = hand_projection(aspect);
            let actual = model.to_cols_array().into_iter().chain([
                projection.x_axis.x,
                projection.y_axis.y,
                projection.z_axis.w,
            ]);
            for (index, (actual, expected)) in actual.zip(expected).enumerate() {
                assert!(
                    (actual - expected).abs() <= 2.0e-6,
                    "{case} at aspect {aspect}, element {index}: {actual} vs {expected}"
                );
            }
        }
    }
}

#[test]
fn filled_map_and_empty_arm_matrices_match_the_java_client() {
    let aspect = 1280.0 / 720.0;
    let map_axis_flip = Mat4::from_translation(Vec3::new(64.0, 64.0, 0.0))
        * Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0))
        * Mat4::from_translation(Vec3::new(-64.0, -64.0, 0.0));
    let mut checked = 0usize;
    for line in MAP_AND_CAMERA_TRACE.lines() {
        let mut fields = line.split_ascii_whitespace();
        let kind = fields.next().unwrap();
        if kind == "world_camera" {
            continue;
        }
        let name = fields.next().unwrap();
        let pitch: f32 = fields.next().unwrap().parse().unwrap();
        let swing: f32 = fields.next().unwrap().parse().unwrap();
        let lowered: f32 = fields.next().unwrap().parse().unwrap();
        let sway_pitch: f32 = fields.next().unwrap().parse().unwrap();
        let sway_yaw: f32 = fields.next().unwrap().parse().unwrap();
        let fov: f32 = fields.next().unwrap().parse().unwrap();
        let hurt_roll: f32 = fields.next().unwrap().parse().unwrap();
        let expected: [f32; 19] = std::array::from_fn(|_| fields.next().unwrap().parse().unwrap());
        assert!(fields.next().is_none(), "{kind} {name} has extra elements");

        let pose = HandPose {
            pitch,
            swing,
            lowered,
            sway: [sway_pitch, sway_yaw],
            ..HandPose::default()
        };
        let model = view_roll(hurt_roll)
            * match kind {
                "map_card" => pose.map() * map_axis_flip,
                "right_arm" => pose.map_arms().right,
                "left_arm" => pose.map_arms().left,
                "empty_arm" => pose.arm(),
                other => panic!("unexpected trace kind {other}"),
            };
        let projection = hand_projection_fov(aspect, fov);
        let actual = model.to_cols_array().into_iter().chain([
            projection.x_axis.x,
            projection.y_axis.y,
            projection.z_axis.w,
        ]);
        for (index, (actual, expected)) in actual.zip(expected).enumerate() {
            assert!(
                (actual - expected).abs() <= 2.0e-6,
                "{kind} {name}, element {index}: {actual} vs {expected}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 39);
}

#[test]
fn world_camera_bobbing_tilt_and_fov_match_the_java_client() {
    let aspect = 1280.0 / 720.0;
    let eye_height = 1.62f32;
    let first_person_offset = 0.1f32;
    let mut checked = 0usize;
    for line in MAP_AND_CAMERA_TRACE.lines() {
        let mut fields = line.split_ascii_whitespace();
        if fields.next().unwrap() != "world_camera" {
            continue;
        }
        let name = fields.next().unwrap();
        let yaw: f32 = fields.next().unwrap().parse().unwrap();
        let pitch: f32 = fields.next().unwrap().parse().unwrap();
        let walked: f32 = fields.next().unwrap().parse().unwrap();
        let amount: f32 = fields.next().unwrap().parse().unwrap();
        let tilt: f32 = fields.next().unwrap().parse().unwrap();
        let bob_on = fields.next().unwrap() == "1";
        let fov: f32 = fields.next().unwrap().parse().unwrap();
        let hurt_roll: f32 = fields.next().unwrap().parse().unwrap();
        let expected: [f32; 19] = std::array::from_fn(|_| fields.next().unwrap().parse().unwrap());
        assert!(
            fields.next().is_none(),
            "world_camera {name} has extra elements"
        );

        let mut camera = Camera::new(
            Vec3::new(0.0, eye_height, 0.0),
            (180.0 - yaw).to_radians(),
            (-pitch).to_radians(),
        );
        camera.fov_y = fov.to_radians();
        camera.shift(-camera.forward() * first_person_offset);
        let eye = view_roll(hurt_roll)
            * camera_bob(
                bob_on,
                Bobbing {
                    walked,
                    amount,
                    tilt,
                },
            );
        let projection = Mat4::perspective_rh(camera.fov_y, aspect, 0.05, 1000.0);
        let view = projection.inverse() * camera.view_proj_with(aspect, eye);
        let actual = view.to_cols_array().into_iter().chain([
            projection.x_axis.x,
            projection.y_axis.y,
            projection.z_axis.w,
        ]);
        for (index, (actual, expected)) in actual.zip(expected).enumerate() {
            assert!(
                (actual - expected).abs() <= 2.0e-5,
                "world_camera {name}, element {index}: {actual} vs {expected}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 23);
}
