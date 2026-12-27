mod animal_poses;
pub mod biome_tint;
pub mod block_entities;
pub mod block_things;
pub mod clouds;
pub mod conduit;
pub mod dev_pose;
pub mod dragon;
pub mod end_crystal;
pub mod end_flash;
pub mod entities;
pub mod fishing;
pub mod flames;
pub mod fog;
mod ghast_nautilus;
pub mod glide;
pub mod glint_sprites;
pub mod golem_statue;
pub mod hand;
pub mod hanging;
pub mod leash;
pub mod mesher;
pub mod mob_models;
pub mod models;
pub mod outline_edges;
pub mod passing_elder;
pub mod passive_models;
mod passive_more;
mod prebake;
pub mod primed;
pub mod projectiles;
pub(crate) mod see_through;
pub mod shot_objects;
pub mod sky_light;
pub mod starfield;
pub mod stuck;
mod swim_stroke;
pub mod use_arms;
pub mod vehicles;
mod young;

pub use dragon::{
    DRAGON_DISSOLVE, DRAGON_EYES, DRAGON_EYES_AT, DRAGON_MODEL, DRAGON_TEX_SIZE, DRAGON_TEXTURE,
    DRAGON_TRAIL, DragonPose, is_dragon, keep_dragon_eyes, pose_dragon,
};
pub use end_crystal::{
    BEAM_CELL_SIZE, BEAM_TEX_SIZE, BEAM_TEXTURE, BeamVertex, CRYSTAL_AGE_PIN, CRYSTAL_TEX_SIZE,
    CRYSTAL_TEXTURE, beam_cell, beam_end, beam_triangles, centre_height, crystal_age,
    crystal_quads,
};
pub(crate) use entities::glow::GlowOutline;
pub use entities::{
    CELL_SIZE, EntitiesV774, EntityMeshV774, EntityVertex, GLINT_TEX_SIZE, GlintClock,
    SHEET_HEIGHT, SHEET_SIZE, SHEET_SLOTS, SOLID_ALPHA, sheet_uv,
};
pub use flames::{FLAME_TEX_SIZE, fire_immune, flame_quads, layer_count};
pub use ghast_nautilus::{drop_lower_lip, state_model};
pub use glint_sprites::{GlintSprites, SpritePlace};
pub use mesher::{
    CornerLight, DEFAULT_BIOME_BLEND, LoneBlockLight, MesherV774, SideLights, mesh_column, tint_rgb,
};
pub use mob_models::{
    ARMOUR_TEX_SIZE, ArmourPiece, Baby, DEFAULT_STAND_POSES, Glow, GlowKind, GuardianPose,
    MAX_PARTS, MOB_MODELS, MobModel, MobPart, MobPose, MobQuad, PartAnim, PiglinArms,
    VILLAGER_TEX_SIZE, build_quads, mob_model, villager_layer_quads,
};
pub use models::{MAX_V774_TILES, ModelSetV774, TintKind, V774Model, V774Quad};
pub use passive_models::{Layer, Layers, Look, PASSIVE_MODELS, PModel, passive_model};
pub use projectiles::{
    PROJECTILE_TEX_SIZE, arrow_quads, flight_rotation, held_trident_quads, shake_tilt,
    trident_quads,
};
pub use vehicles::{
    VEHICLE_MODELS, VehiclePose, hull_opening, is_vehicle, pose_vehicle, vehicle_model,
};

/// The terrain shader with the 1.21.11 passes.
pub(crate) const TERRAIN_SHADER: &str =
    concat!(include_str!("../shader.wgsl"), include_str!("terrain.wgsl"));

#[cfg(test)]
mod tests {
    #[test]
    fn terrain_shader_parses_and_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let module = wgpu::naga::front::wgsl::parse_str(super::TERRAIN_SHADER).unwrap();
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap();
        for name in [
            "vs_v774",
            "fs_v774_opaque",
            "fs_v774_cutout",
            "fs_v774_translucent",
        ] {
            assert!(module.entry_points.iter().any(|e| e.name == name), "{name}");
        }
    }
}
