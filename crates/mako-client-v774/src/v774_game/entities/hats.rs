//! Mako's model cosmetics on the players: hats, and whatever else hangs on a body. Who wears what, the
//! shapes and the textures come from [`model_cosmetics`], the same as in 1.8.9; here is which gear of this
//! version hides them, and which parts of its models they follow.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use mako_client_cosmetics::model_cosmetics::{self, Slots};
use mako_protocol::v774::slot::Slot;
use mako_render::v774::{
    ArmourPiece, COSMETIC_PLACES, EntityMeshV774, MobModel, Wearer, body_parts,
    cosmetic_texture_at, cosmetic_white_at,
};
use mako_render::{Attach, WornModel};
use mako_world_v774::{Entity, World};

use super::cosmetics::{Cosmetics, hat_cells};
use super::{EntitiesV774Client, armour, worn_head};
use crate::v774_server_hud::PLAYER;

/// The armour in the order of [`Attach::armour_slot`], and where the inventory has it.
const PIECES: [ArmourPiece; 4] = [
    ArmourPiece::Feet,
    ArmourPiece::Legs,
    ArmourPiece::Chest,
    ArmourPiece::Head,
];
const ARMOUR_MENU: [usize; 4] = [8, 7, 6, 5];

pub(super) struct Hats {
    pub(super) own: Option<Arc<str>>,
    /// The camera is in the own head.
    pub(super) from_within: bool,
    pub(super) slots: Slots,
    white: bool,
    /// What everybody wears in the pictures of the shot tool.
    #[cfg(feature = "dev")]
    pub(super) shown_on_all: Option<Arc<str>>,
}

impl Default for Hats {
    fn default() -> Self {
        Self {
            own: None,
            from_within: false,
            slots: Slots::new(COSMETIC_PLACES),
            white: false,
            #[cfg(feature = "dev")]
            shown_on_all: None,
        }
    }
}

#[cfg(feature = "dev")]
impl Hats {
    /// `MAKO_SHOT_HAT=test` puts the test hat on all players, `test_moving` one that moves and shines. Anything
    /// else is a folder with the `geometry.json` and `texture.png` of a hat, to look at it on this computer.
    pub(super) fn wear_for_pictures(&mut self) {
        use super::test_hat::{MOVING, hat};
        const NAME: &str = "hat_shown";
        let Some(choice) = std::env::var_os("MAKO_SHOT_HAT") else {
            return;
        };
        let item = match choice.to_str() {
            Some("test") => hat(NAME, Attach::Head, ""),
            Some("test_moving") => hat(NAME, Attach::Head, MOVING),
            _ => read_hat(std::path::Path::new(&choice)),
        };
        match item {
            Ok(item) => {
                self.shown_on_all = Some(item.item.clone());
                model_cosmetics::apply(vec![item]);
            }
            Err(error) => log::warn!("cannot read the hat in MAKO_SHOT_HAT: {error:#}"),
        }
    }
}

#[cfg(feature = "dev")]
fn read_hat(folder: &std::path::Path) -> anyhow::Result<model_cosmetics::ModelItem> {
    // The client gives some of its own items a movement by their name.
    let name = folder.file_name().and_then(|name| name.to_str());
    let name = name.ok_or_else(|| anyhow::anyhow!("{} has no name", folder.display()))?;
    let file = |name: &str| std::fs::read(folder.join(name));
    let (geometry, png) = (file("geometry.json")?, file("texture.png")?);
    let (model, image) = model_cosmetics::read_art(name, &geometry, &png, Attach::Head)?;
    Ok(model_cosmetics::ModelItem {
        model: Arc::new(model),
        texture: Arc::new(image),
        ..super::test_hat::hat(name, Attach::Head, "")?
    })
}

/// What a player wears that a cosmetic can be in the way of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Gear {
    /// In the order of [`PIECES`].
    armour: [bool; 4],
    /// Something that is no armour is on the head: a block, a skull or any other item.
    crowned: bool,
    wings: bool,
}

impl Gear {
    fn hides(self, worn: &WornModel) -> bool {
        let back = worn.model.attach() == Attach::Back && !worn.over_armour;
        let chest = |slot| slot == 2 && self.wings;
        worn.is_hidden(|slot| self.armour[slot] || chest(slot), self.crowned) || back && self.wings
    }
}

impl Cosmetics {
    /// The item on a player, as far as it can be drawn: known, allowed, and with its texture loaded.
    fn worn(&mut self, uuid: u128, own: bool) -> Option<WornModel> {
        if !self.allowed || own && self.own_hidden {
            return None;
        }
        #[cfg(feature = "dev")]
        let shown_on_all = self.hats.shown_on_all.clone();
        #[cfg(not(feature = "dev"))]
        let shown_on_all = None;
        let item = shown_on_all.or_else(|| {
            if own {
                self.hats.own.clone()
            } else {
                model_cosmetics::hat_of(uuid)
            }
        })?;
        self.hats.slots.worn_by(&item, if own { 0 } else { uuid })
    }

    /// Once per frame: puts textures that are missing on the sheet, `write` takes the place of a picture.
    pub fn load_hats(&mut self, write: impl Fn([u32; 2], &mako_assets::Image) -> bool) {
        let first = hat_cells();
        if !self.hats.white {
            let white = mako_assets::Image {
                width: 1,
                height: 1,
                rgba: vec![255; 4],
            };
            self.hats.white = write(cosmetic_white_at(first), &white);
        }
        self.hats
            .slots
            .load(|index, texture| write(cosmetic_texture_at(first, index), texture));
    }

    /// Changes whenever a kept picture of the own player shows an old state of what it wears.
    pub fn own_hat_key(&mut self, uuid: u128) -> Option<(usize, u16, bool, u32)> {
        let worn = self.worn(uuid, true)?;
        Some((
            Arc::as_ptr(&worn.model) as usize,
            worn.texture,
            worn.replaces_helmet,
            worn.phase.to_bits(),
        ))
    }
}

impl EntitiesV774Client {
    /// How far the own hat rises above the head, for the name tag over it.
    pub fn own_hat_rise(&mut self, world: &World, uuid: u128) -> f32 {
        self.own_hat(world, uuid).map_or(0.0, |hat| hat.worn.rise())
    }

    /// What an entity of the world shows.
    pub(super) fn hat_on(&mut self, world: &World, entity: &Entity, name: &str) -> Option<HatOn> {
        if name != PLAYER {
            return None;
        }
        let own = self.own_profile.uuid == Some(entity.uuid);
        // A sleeper sees the own body, with nothing of ours before the eyes.
        if own && self.cosmetics.hats.from_within {
            return None;
        }
        let stacks = PIECES.map(|piece| entity.equipment.get(&armour::equipment_slot(piece)));
        self.hat_over(world, entity.uuid, own, stacks)
    }

    /// What the own player shows in a screen, in the armour of the inventory.
    pub(super) fn own_hat(&mut self, world: &World, uuid: u128) -> Option<HatOn> {
        let stacks = ARMOUR_MENU.map(|menu| world.inventory.player_slots.get(menu));
        self.hat_over(world, uuid, true, stacks)
    }

    pub(super) fn bare_hat(&mut self, world: &World, uuid: u128) -> Option<HatOn> {
        self.hat_over(world, uuid, true, [None; 4])
    }

    fn hat_over(
        &mut self,
        world: &World,
        uuid: u128,
        own: bool,
        stacks: [Option<&Slot>; 4],
    ) -> Option<HatOn> {
        let worn = self.cosmetics.worn(uuid, own)?;
        let gear = self.gear(world, stacks);
        (!gear.hides(&worn)).then(|| HatOn {
            helmet_off: worn.takes_helmet_off(gear.crowned),
            worn,
        })
    }

    fn gear(&self, world: &World, stacks: [Option<&Slot>; 4]) -> Gear {
        let mut gear = Gear::default();
        for ((stack, piece), worn) in stacks.into_iter().zip(PIECES).zip(&mut gear.armour) {
            let Some((stack, item)) = stack
                .filter(|stack| !stack.is_empty())
                .and_then(|stack| Some((stack, world.item_name(stack.item_id)?)))
            else {
                continue;
            };
            let skull = piece == ArmourPiece::Head && worn_head::HeadKind::of_item(item).is_some();
            match armour::asset_of(item, stack, piece) {
                Some(_) if skull => gear.crowned = true,
                // An asset that no pack has shows nothing.
                Some(armour::Asset::Custom(id)) => {
                    *worn = !self.custom_armour.layers(id, piece).is_empty();
                }
                Some(armour::Asset::Material(_)) => *worn = true,
                None => gear.crowned |= piece == ArmourPiece::Head,
            }
            gear.wings |= piece == ArmourPiece::Chest && armour::wears_wings(Some(item), stack);
        }
        gear
    }

    /// Draws it on the player whose part matrices were just made. `scene` takes them to where they are
    /// drawn.
    pub(super) fn draw_hat(
        &mut self,
        hat: &HatOn,
        model: &MobModel,
        scene: Mat4,
        brightness: f32,
        eye: Vec3,
        mesh: &mut EntityMeshV774,
    ) {
        let wearer = Wearer {
            parts: body_parts(model, &self.part_mats.0, scene),
            brightness,
            eye,
        };
        mesh.push_cosmetic(&hat.worn, &wearer, hat_cells(), &mut self.armour_quads);
    }
}

/// A cosmetic that is drawn now.
pub(super) struct HatOn {
    worn: WornModel,
    helmet_off: bool,
}

/// Whether `hat` takes this piece of armour off.
pub(super) fn off(piece: ArmourPiece, hat: &Option<HatOn>) -> bool {
    piece == ArmourPiece::Head && hat.as_ref().is_some_and(|hat| hat.helmet_off)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::{Mutex, MutexGuard, Once, PoisonError};

    use mako_protocol::v774::configuration::{Registry, RegistryEntry};
    use mako_protocol::v774::entities::LpVec3;
    use mako_protocol::v774::entities::clientbound::{
        ACTION_ADD_PLAYER, ACTION_UPDATE_GAME_MODE, PlayerInfoEntry, PlayerInfoUpdate, SpawnEntity,
    };
    use mako_render::v774::{CELL_SIZE, COSMETIC_CELLS, EntityVertex, SHEET_HEIGHT, SHEET_SIZE};

    use super::super::test_hat::hat;
    use super::super::*;
    use super::*;

    const PLAYER_UUID: u128 = 0x5a << 90;
    const ID: i32 = 2;
    const HAT: &str = "hat_test_head";
    const PACK: &str = "hat_test_back";
    const PLATE: &str = "hat_test_body";
    const ITEMS: [&str; 6] = [
        "air",
        "diamond_helmet",
        "elytra",
        "carved_pumpkin",
        "skeleton_skull",
        "diamond_chestplate",
    ];
    const HELMET: i32 = 1;
    const ELYTRA: i32 = 2;
    const PUMPKIN: i32 = 3;
    const SKULL: i32 = 4;
    const CHESTPLATE: i32 = 5;
    /// The corners of a box, of which the test hat has two.
    const BOX: usize = 24;

    /// The setting is one for the whole program: a test that reads it holds this.
    fn hats_replace_helmets(on: bool) -> MutexGuard<'static, ()> {
        static SETTING: Mutex<()> = Mutex::new(());
        let guard = SETTING.lock().unwrap_or_else(PoisonError::into_inner);
        static ITEMS: Once = Once::new();
        ITEMS.call_once(|| {
            let items = [
                (HAT, Attach::Head),
                (PACK, Attach::Back),
                (PLATE, Attach::Body),
            ];
            model_cosmetics::apply(items.map(|(n, at)| hat(n, at, "").unwrap()).to_vec());
        });
        model_cosmetics::set_hats_replace_helmets(on);
        guard
    }

    fn registry(id: &str, names: &[&str]) -> Registry {
        let entry = |name: &&str| RegistryEntry {
            id: format!("minecraft:{name}"),
            data: None,
        };
        Registry {
            id: format!("minecraft:{id}"),
            entries: names.iter().map(entry).collect(),
        }
    }

    fn stack(item_id: i32) -> Slot {
        Slot {
            count: 1,
            item_id,
            ..Slot::default()
        }
    }

    /// One player with these items in the slots of the entity's equipment.
    fn world(gear: &[(u8, i32)]) -> World {
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let registries = [
            registry("entity_type", &["player"]),
            registry("item", &ITEMS),
        ];
        world.registries =
            mako_world_v774::RegistryLookups::from_registries(&registries, &[]).unwrap();
        world.entities.spawn(&SpawnEntity {
            entity_id: ID,
            uuid: PLAYER_UUID,
            kind: 0,
            position: [4.0, 64.0, 0.0],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        let entity = world.entities.get_mut(ID).unwrap();
        for &(slot, item) in gear {
            entity.equipment.insert(slot, stack(item));
        }
        world.players.apply_update(&PlayerInfoUpdate {
            actions: ACTION_ADD_PLAYER,
            entries: vec![PlayerInfoEntry {
                uuid: PLAYER_UUID,
                name: Some("Player".into()),
                ..Default::default()
            }],
        });
        world
    }

    fn client(item: Option<&str>) -> EntitiesV774Client {
        let mut client = EntitiesV774Client::default();
        client.own_profile.uuid = Some(PLAYER_UUID);
        client.cosmetics.hats.own = item.map(Arc::from);
        client
    }

    /// The player as drawn; `loaded`: once the textures are there.
    fn drawn_by(client: &mut EntitiesV774Client, world: &World, loaded: bool) -> EntityMeshV774 {
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut mesh = EntityMeshV774::default();
        for _ in 0..if loaded { 3 } else { 1 } {
            client.fill(
                &EntityScene {
                    world,
                    camera: &camera,
                    aspect: 16.0 / 9.0,
                    dt: 0.0,
                    local_id: 99,
                    viewer: Viewer::default(),
                    render_distance: 8,
                    water: None,
                },
                &mut mesh,
            );
            client.cosmetics.load_hats(|_, _| true);
        }
        mesh
    }

    /// What the player wears, with the items of the hat's own cells last.
    fn worn(item: Option<&str>, world: &World) -> Vec<EntityVertex> {
        let mut mesh = drawn_by(&mut client(item), world, true);
        mesh.toggle_worn();
        mesh.vertices()
    }

    fn of_a_hat(vertices: &[EntityVertex]) -> usize {
        let cells = hat_cells()..hat_cells() + COSMETIC_CELLS;
        let cell = |v: &&EntityVertex| {
            let [x, y] = [v.uv[0] * SHEET_SIZE as f32, v.uv[1] * SHEET_HEIGHT as f32];
            cells.contains(
                &((y as u32 / CELL_SIZE) as u16 * COLUMNS + (x as u32 / CELL_SIZE) as u16),
            )
        };
        vertices.iter().filter(cell).count()
    }

    fn text(vertices: &[EntityVertex]) -> String {
        format!("{vertices:?}")
    }

    #[test]
    fn the_cosmetics_page_shows_the_picked_hat_on_a_bare_player_and_alone() {
        use crate::v774_mod_menu::{HatPicture, LockerStand};

        let _setting = hats_replace_helmets(true);
        let mut world = world(&[]);
        world.inventory.player_slots.resize(46, Slot::default());
        let mut client = client(None);
        let stand = |hat: Option<&str>, pictured: Option<&str>| LockerStand {
            player: true,
            feet: (100.0, 200.0),
            height: 60.0,
            yaw: 155.0,
            cape: mako_client_cosmetics::cosmetics::CapeChoice::NONE,
            hat: hat.map(Arc::from),
            pictures: pictured
                .map(|item| HatPicture {
                    centre: (20.0, 30.0),
                    height: 20.0,
                    yaw: 0.0,
                    item: item.into(),
                })
                .into_iter()
                .collect(),
        };
        let quads = |client: &mut EntitiesV774Client, world: &World, stand: &LockerStand| {
            let mut mesh = EntityMeshV774::default();
            for _ in 0..2 {
                client.fill_locker(world, PLAYER_UUID, stand, &mut mesh);
                client.cosmetics.load_hats(|_, _| true);
            }
            mesh.quad_count()
        };

        let bare = quads(&mut client, &world, &stand(None, None));
        let hatted = quads(&mut client, &world, &stand(Some(HAT), None));
        assert!(hatted > bare);
        assert!(quads(&mut client, &world, &stand(None, Some(HAT))) > bare);
        let alone = LockerStand {
            player: false,
            ..stand(None, Some(HAT))
        };
        let pictured = quads(&mut client, &world, &alone);
        assert!(pictured > 0 && pictured < bare);
        assert_eq!(client.cosmetics.hats.own, None);

        world.inventory.player_slots[6] = stack(ELYTRA);
        assert_eq!(quads(&mut client, &world, &stand(None, None)), bare);
    }

    #[test]
    fn a_hat_is_two_boxes_more_on_the_player() {
        let _setting = hats_replace_helmets(true);
        let bare = worn(None, &world(&[]));
        let hatted = worn(Some(HAT), &world(&[]));
        assert_eq!(of_a_hat(&bare), 0);
        assert_eq!(of_a_hat(&hatted), 2 * BOX);
        assert_eq!(hatted.len(), bare.len() + 2 * BOX);
    }

    #[test]
    fn a_hat_takes_the_helmet_off_or_stays_away_as_the_setting_says() {
        let helmet = world(&[(worn_head::HEAD, HELMET)]);
        {
            let _setting = hats_replace_helmets(true);
            let bare_headed = worn(Some(HAT), &world(&[]));
            assert_eq!(text(&worn(Some(HAT), &helmet)), text(&bare_headed));
        }
        let _setting = hats_replace_helmets(false);
        let without = worn(None, &helmet);
        assert!(!without.is_empty());
        assert_eq!(text(&worn(Some(HAT), &helmet)), text(&without));
    }

    #[test]
    fn a_block_or_a_skull_on_the_head_hides_the_hat() {
        for on in [true, false] {
            let _setting = hats_replace_helmets(on);
            for item in [PUMPKIN, SKULL] {
                let crowned = world(&[(worn_head::HEAD, item)]);
                let hatted = worn(Some(HAT), &crowned);
                assert_eq!(text(&hatted), text(&worn(None, &crowned)));
            }
        }
    }

    /// The dead tip over on their side, and what is on the head with them.
    #[test]
    fn what_is_on_the_head_falls_with_the_dead() {
        let _setting = hats_replace_helmets(true);
        for (item, gear) in [
            (Some(HAT), vec![]),
            (None, vec![(worn_head::HEAD, SKULL)]),
            (None, vec![(worn_head::HEAD, HELMET)]),
        ] {
            let mut world = world(&gear);
            let mut client = client(item);
            let mut standing = drawn_by(&mut client, &world, true);
            let entity = world.entities.get_mut(ID).unwrap();
            entity.metadata.insert(9, EntityDataValue::Float(0.0));
            // One call plays ten ticks at most, and the fall takes thirteen.
            for _ in 0..2 {
                std::sync::Arc::make_mut(&mut client.motions).advance(0.5, &world.entities);
            }
            let mut lying = drawn_by(&mut client, &world, false);
            standing.toggle_worn();
            lying.toggle_worn();
            let (standing, lying) = (standing.vertices(), lying.vertices());
            assert_eq!(standing.len(), lying.len());
            assert_eq!(of_a_hat(&lying), item.map_or(0, |_| 2 * BOX));

            let feet = Vec3::new(4.0, 0.0, 0.0);
            let angle = mako_render::v774::death_fall("minecraft:player", 20.0).unwrap();
            let facing = Mat4::from_translation(feet) * Mat4::from_rotation_y(std::f32::consts::PI);
            let fall = facing * Mat4::from_rotation_z(angle) * facing.inverse();
            let mut on_the_head = 0;
            for (up, down) in standing.iter().zip(&lying) {
                let (up, down) = (Vec3::from(up.pos), Vec3::from(down.pos));
                // Above the shoulders; the arms sway.
                if up.y > 1.45 {
                    on_the_head += 1;
                    assert!(
                        down.distance(fall.transform_point3(up)) < 1e-4,
                        "{up} {down}"
                    );
                    assert!(down.y.abs() < 0.6, "{down}");
                }
            }
            assert!(on_the_head >= BOX / 2, "{on_the_head}");
        }
    }

    #[test]
    fn a_helmet_stays_until_the_texture_of_the_hat_is_there() {
        let _setting = hats_replace_helmets(true);
        let helmet = world(&[(worn_head::HEAD, HELMET)]);
        let mut early = drawn_by(&mut client(Some(HAT)), &helmet, false);
        early.toggle_worn();
        assert_eq!(text(&early.vertices()), text(&worn(None, &helmet)));
    }

    #[test]
    fn nobody_unseen_wears_a_hat() {
        let _setting = hats_replace_helmets(true);
        let mut invisible = world(&[(worn_head::HEAD, HELMET)]);
        let entity = invisible.entities.get_mut(ID).unwrap();
        entity.metadata.insert(0, EntityDataValue::Byte(0x20));
        let helmet = worn(None, &invisible);
        assert!(!helmet.is_empty());
        assert_eq!(text(&worn(Some(HAT), &invisible)), text(&helmet));

        invisible.players.apply_update(&PlayerInfoUpdate {
            actions: ACTION_UPDATE_GAME_MODE,
            entries: vec![PlayerInfoEntry {
                uuid: PLAYER_UUID,
                game_mode: Some(3),
                ..Default::default()
            }],
        });
        assert_eq!(of_a_hat(&worn(Some(HAT), &invisible)), 0);
    }

    #[test]
    fn a_server_can_forbid_hats() {
        let _setting = hats_replace_helmets(true);
        let helmet = world(&[(worn_head::HEAD, HELMET)]);
        let mut client = client(Some(HAT));
        client.cosmetics.allowed = false;
        let mut mesh = drawn_by(&mut client, &helmet, true);
        mesh.toggle_worn();
        assert_eq!(text(&mesh.vertices()), text(&worn(None, &helmet)));
    }

    /// The own player in bed with a helmet on, seen from within its head or from outside.
    fn asleep(item: Option<&str>, within: bool) -> Vec<EntityVertex> {
        let (empty, helmet) = (Slot::default(), stack(HELMET));
        let mut client = client(item);
        client.set_own(OwnView {
            id: 7,
            uuid: PLAYER_UUID,
            shown: true,
            dead: false,
            from_within: within,
            feet: [4.0, 64.0, 0.0],
            yaw: 0.0,
            pitch: 0.0,
            pose: mako_physics_v774::Pose::Sleeping,
            burning: false,
            invisible: false,
            glowing: false,
            left_handed: false,
            skin_parts: 0x7f,
            using: None,
            stuck: [0; 2],
            spinning: false,
            cape_step: 0.0,
            equipment: [&empty, &empty, &empty, &empty, &empty, &helmet],
            height: 0.2,
            riders: &[],
        });
        let mut world = world(&[]);
        world.entities.clear();
        let mut mesh = drawn_by(&mut client, &world, true);
        mesh.toggle_worn();
        mesh.vertices()
    }

    #[test]
    fn the_own_hat_is_not_before_the_eyes_in_bed() {
        let _setting = hats_replace_helmets(true);
        assert_eq!(of_a_hat(&asleep(Some(HAT), false)), 2 * BOX);
        let helmet = asleep(None, true);
        assert!(!helmet.is_empty());
        assert_eq!(text(&asleep(Some(HAT), true)), text(&helmet));
    }

    #[test]
    fn other_players_wear_what_the_backend_says() {
        let _setting = hats_replace_helmets(true);
        let world = world(&[]);
        let mut client = client(None);
        client.own_profile.uuid = Some(1);
        model_cosmetics::remember(&[PLAYER_UUID], [(PLAYER_UUID, HAT.into())]);
        let mut mesh = drawn_by(&mut client, &world, true);
        model_cosmetics::remember(&[PLAYER_UUID], []);
        mesh.toggle_worn();
        assert_eq!(of_a_hat(&mesh.vertices()), 2 * BOX);
    }

    #[test]
    fn an_unknown_hat_is_no_hat() {
        let _setting = hats_replace_helmets(true);
        let helmet = world(&[(worn_head::HEAD, HELMET)]);
        let unknown = worn(Some("hat_of_nobody"), &helmet);
        assert_eq!(text(&unknown), text(&worn(None, &helmet)));
    }

    #[test]
    fn wings_and_a_chestplate_leave_no_room_for_what_hangs_there() {
        let _setting = hats_replace_helmets(true);
        let winged = world(&[(4, ELYTRA)]);
        let plated = world(&[(4, CHESTPLATE)]);
        assert_eq!(of_a_hat(&worn(Some(PACK), &world(&[]))), 2 * BOX);
        assert_eq!(of_a_hat(&worn(Some(PACK), &plated)), 2 * BOX);
        assert_eq!(of_a_hat(&worn(Some(PACK), &winged)), 0);
        assert_eq!(of_a_hat(&worn(Some(PLATE), &world(&[]))), 2 * BOX);
        assert_eq!(of_a_hat(&worn(Some(PLATE), &plated)), 0);
        assert_eq!(of_a_hat(&worn(Some(PLATE), &winged)), 0);
        assert_eq!(of_a_hat(&worn(Some(HAT), &winged)), 2 * BOX);
    }

    #[test]
    fn the_player_in_the_inventory_wears_the_hat_by_the_same_rules() {
        let doll = |item: Option<&str>, helmet: Option<i32>, hidden: bool| {
            let mut world = world(&[]);
            if let Some(helmet) = helmet {
                world.inventory.player_slots.resize(46, Slot::default());
                world.inventory.player_slots[5] = stack(helmet);
            }
            let mut client = client(item);
            let mut mesh = EntityMeshV774::default();
            for _ in 0..2 {
                let hands = PreviewHands {
                    selected: 0,
                    left_handed: false,
                    hidden,
                    layers: 0x7f,
                    bare: false,
                };
                let look = mako_render::player_model::InventoryLook::new(0.0, 0.0);
                client.fill_inventory_player(
                    &world,
                    PLAYER_UUID,
                    hands,
                    look,
                    Mat4::IDENTITY,
                    &mut mesh,
                );
                client.cosmetics.load_hats(|_, _| true);
            }
            mesh.vertices()
        };
        {
            let _setting = hats_replace_helmets(true);
            let hatted = doll(Some(HAT), None, false);
            assert_eq!(of_a_hat(&hatted), 2 * BOX);
            assert_eq!(text(&doll(Some(HAT), Some(HELMET), false)), text(&hatted));
            assert_eq!(of_a_hat(&doll(Some(HAT), Some(PUMPKIN), false)), 0);
            assert_eq!(of_a_hat(&doll(Some(HAT), None, true)), 0);
        }
        let _setting = hats_replace_helmets(false);
        assert_eq!(
            text(&doll(Some(HAT), Some(HELMET), false)),
            text(&doll(None, Some(HELMET), false))
        );
    }

    #[test]
    fn a_kept_picture_is_made_again_when_the_hat_or_the_setting_changes() {
        let key = |item: Option<&str>, on: bool| {
            let _setting = hats_replace_helmets(on);
            let mut client = client(item);
            client.cosmetics.own_hat_key(PLAYER_UUID);
            client.cosmetics.load_hats(|_, _| true);
            let key = client.cosmetics.own_hat_key(PLAYER_UUID);
            assert_eq!(client.cosmetics.own_hat_key(PLAYER_UUID), key);
            key
        };
        assert_eq!(key(None, true), None);
        assert!(key(Some(HAT), true).is_some());
        assert_ne!(key(Some(HAT), true), key(Some(HAT), false));
        assert_ne!(key(Some(HAT), true), key(Some(PACK), true));
    }
}
