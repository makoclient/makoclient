//! Vehicles, items, projectiles and what hangs on walls against the pictures of the real client.

use mako_assets::MinecraftDir;
use mako_client_base::object_layers::{self, ObjectInstance};
use mako_render::object_draw::Gaze;
use mako_render::{MapCard, block_models};
use mako_world::EntityKind;

use crate::judge::Gallery;
use crate::map_card::{self, ITEM_MAP, MAP};
use crate::object_cases::{self, ObjectCase};
use crate::pixels::View;
use crate::studio::{Studio, lamp};
use crate::{Result, VERSION, traces};

const HELD: usize = 0;

/// The angles of `ObjectProbe.java`, by the last part of the name of a view.
fn gaze(view: &View) -> Gaze {
    let (yaw, pitch) = if view.name.ends_with('0') {
        (30.0, 25.0)
    } else {
        (195.0, -20.0)
    };
    Gaze { yaw, pitch }
}

fn draw(studio: &mut Studio, case: &ObjectCase, view: &View) -> Result<Vec<[u8; 3]>> {
    let lamp = lamp(view, case.light);
    let value = |name: &str| case.values.get(name).copied();
    studio.draw(view, |mesh, icons, shot| {
        let at = (case.at - shot.origin.as_dvec3()).as_vec3();
        if let EntityKind::Painting { motive, direction } = case.entity.kind {
            return mesh.painting(at, motive, direction, |_| lamp);
        }
        let object = ObjectInstance {
            entity: &case.entity,
            id: case.id,
            at,
            block: at,
            yaw: case.yaw,
            pitch: case.pitch,
            // The recording is made at the very end of a tick.
            age: (value("age").unwrap_or(0.0) + 1.0).next_down(),
            partial: 1.0f32.next_down(),
            hit: value("hit").unwrap_or(0.0),
            shake: value("shake").unwrap_or(0.0),
            fuse: value("fuse"),
            hover: value("hover").unwrap_or(0.0),
            lamp,
            brightness: 1.0,
        };
        let (_, map_icons) = map_card::card();
        let map = MapCard {
            slot: 0,
            icons: &map_icons,
        };
        let known = case.entity.equipment[HELD]
            .as_ref()
            .is_some_and(|held| (held.item, held.damage) == (ITEM_MAP, MAP));
        object_layers::draw(mesh, &object, gaze(view), icons, known.then_some(&map));
    })
}

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn objects_match_the_real_client() -> Result {
    let cases = object_cases::read(&traces().join("block-mesh-189.bin.gz.objects.gz"))?;
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    block_models::install_from_jar(&mut jar);
    let mut studio = Studio::new(&mut jar)?;
    let mut gallery = Gallery::new("object-pixels-189")?;
    for case in &cases {
        for view in &case.views {
            if gallery.wants(view) {
                gallery.show(view, &draw(&mut studio, case, view)?)?;
            }
        }
    }
    gallery.close()
}
