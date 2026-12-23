//! Mobs with their looks, armour and items against the pictures of the real client.

use mako_assets::MinecraftDir;
use mako_client_base::mob_layers;
use mako_render::block_models;

use crate::judge::Gallery;
use crate::studio::Studio;
use crate::{Result, VERSION, mob_cases, traces};

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn mobs_match_the_real_client() -> Result {
    let cases = mob_cases::read(&traces().join("block-mesh-189.bin.gz.mobs.gz"))?;
    let mut jar = MinecraftDir::locate()?.version(VERSION)?;
    block_models::install_from_jar(&mut jar);
    let mut studio = Studio::new(&mut jar)?;
    let mut gallery = Gallery::new("mob-pixels-189")?;
    for case in &cases {
        for view in case
            .views
            .iter()
            .filter(|view| gallery.wants(view))
            .collect::<Vec<_>>()
        {
            let ours = studio.draw(view, |mesh, icons, shot| {
                let mut mob = case.mob;
                mob.position -= shot.origin.as_vec3();
                let [sky, block] = case.light;
                mob.light = view.light.inputs.light(sky, block);
                mob_layers::draw(mesh, &mob, &case.equipment, icons);
            })?;
            gallery.show(view, &ours)?;
        }
    }
    gallery.close()
}
