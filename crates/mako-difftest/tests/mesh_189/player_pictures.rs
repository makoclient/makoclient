//! Players and armour stands against the pictures of the real client.

use mako_assets::{MinecraftDir, convert_skin_189};
use mako_client_base::chat::Span;
use mako_client_base::font::BitmapFont;
use mako_client_base::gear;
use mako_client_base::items::ItemIcons;
use mako_client_base::object_layers::{self, ObjectInstance};
use mako_client_base::text::{colored_glyphs, span_lines, spans_width};
use mako_render::block_models;
use mako_render::entities::EntityMesh;
use mako_render::player_model::name_tag_anchor;
use mako_render::{CAPE_SEGMENTS, Cape, PlayerExtras, PlayerInstance, PlayerPose};
use mako_world::SLOT_HELD;

use crate::judge::Gallery;
use crate::pixels::View;
use crate::player_cases::{self, PlayerCase};
use crate::render::Shot;
use crate::studio::{Studio, lamp};
use crate::{Result, VERSION, traces};

const CAPE_SLOT: u16 = 10;
const META_STUCK_ARROWS: usize = 9;

fn stand(mesh: &mut EntityMesh, case: &PlayerCase, lamp: [f32; 3], icons: &ItemIcons, shot: &Shot) {
    let at = (case.at - shot.origin.as_dvec3()).as_vec3();
    let object = ObjectInstance {
        entity: &case.entity,
        id: case.id,
        at,
        block: at,
        yaw: case.body_yaw,
        pitch: case.pitch,
        age: case.age,
        partial: 1.0,
        hit: 0.0,
        shake: 0.0,
        fuse: None,
        hover: 0.0,
        lamp,
        brightness: 1.0,
    };
    object_layers::stand(mesh, &object, case.hurt, icons);
}

fn player(
    mesh: &mut EntityMesh,
    case: &PlayerCase,
    lamp: [f32; 3],
    icons: &ItemIcons,
    shot: &Shot,
) {
    let entity = &case.entity;
    let worn = entity.equipment[SLOT_HELD].as_ref();
    let held = gear::in_hand(icons, worn, case.used, case.casting);
    let crown = gear::head_item(icons, &entity.equipment);
    let instance = PlayerInstance {
        position: (case.at - shot.origin.as_dvec3()).as_vec3(),
        body_yaw: case.body_yaw,
        pose: PlayerPose {
            head_yaw: case.head_yaw,
            head_pitch: case.pitch,
            limb_swing: case.limb_swing,
            limb_amount: case.limb_amount,
            age: case.age,
            swing: case.swing,
            sneaking: entity.is_sneaking(),
            sitting: case.riding,
            arm: gear::arm_pose(worn, case.used.is_some()),
        },
        model: case.model,
        textured: true,
        hurt: case.hurt,
        death: case.death,
        skin: case.skin.map(|skin| skin as u16),
        cape: case.cape.map(|swing| Cape {
            slot: CAPE_SLOT,
            shape: [swing; CAPE_SEGMENTS],
        }),
        layers: entity.skin_parts,
        local: false,
        armour: gear::armour_from(&entity.equipment),
        extras: PlayerExtras {
            id: case.id,
            arrows: entity.meta_int(META_STUCK_ARROWS) as u8,
            head_only: case.spectator,
            ears: case.views[0].name.starts_with("ears"),
        },
    };
    mesh.set_lamp(lamp);
    mesh.set_ghost(entity.is_invisible());
    match case.bed {
        Some(facing) => mesh.player_sleeping_dressed(
            &instance,
            held.as_ref(),
            crown.as_ref(),
            gear::bed_head(facing as u16),
        ),
        None => mesh.player_dressed(&instance, held.as_ref(), crown.as_ref()),
    }
}

fn tag(mesh: &mut EntityMesh, case: &PlayerCase, font: &BitmapFont, view: &View, shot: &Shot) {
    let name = [Span {
        text: "Oracle".into(),
        color: [1.0; 4],
        format: Default::default(),
    }];
    let feet = (case.at - shot.origin.as_dvec3()).as_vec3();
    let sneaking = case.entity.is_sneaking();
    let camera = view.model_view.inverse();
    mesh.label_decorated(
        name_tag_anchor(feet, sneaking),
        camera.x_axis.truncate(),
        camera.y_axis.truncate(),
        spans_width(font, &name),
        (colored_glyphs(font, &name), span_lines(font, &name)),
        sneaking,
    );
}

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn players_match_the_real_client() -> Result {
    let players = player_cases::read(&traces().join("block-mesh-189.bin.gz.players.gz"))?;
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    block_models::install_from_jar(&mut jar);
    let mut studio = Studio::new(&mut jar)?;
    let font = BitmapFont::from_atlas(&jar.gui_atlas()?.image.rgba);
    for (slot, skin) in players.skins.into_iter().enumerate() {
        studio.set_skin(slot as u16, &convert_skin_189(skin)?);
    }
    studio.set_skin(CAPE_SLOT, &players.cape);
    let mut gallery = Gallery::new("player-pixels-189")?;
    for case in &players.cases {
        for view in &case.views {
            if !gallery.wants(view) {
                continue;
            }
            let lamp = lamp(view, case.light);
            let ours = studio.draw(view, |mesh, icons, shot| {
                if case.stand {
                    stand(mesh, case, lamp, icons, shot);
                } else {
                    player(mesh, case, lamp, icons, shot);
                    // Members of a team keep their name when the rest of the screen is hidden.
                    if case.label || case.entity.is_invisible() {
                        tag(mesh, case, &font, view, shot);
                    }
                }
            })?;
            gallery.show(view, &ours)?;
        }
    }
    gallery.close()
}
