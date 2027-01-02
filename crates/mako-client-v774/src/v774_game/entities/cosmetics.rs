//! The Mako cosmetics of the players; what is said here of the capes goes for the hats too (`hats`). Who wears which one comes from the same [`CosmeticsSync`] as in
//! 1.8.9, which the title screen lends to the game: one sign-in for both, and play time goes on.

use std::sync::Arc;
use std::time::Instant;

use mako_client_cosmetics::cosmetics::{self, CapeChoice, Hd};
use mako_client_cosmetics::cosmetics_sync::CosmeticsSync;
use mako_client_cosmetics::model_cosmetics;
use mako_render::badge::Badge;
use mako_render::v774::{COSMETIC_CELLS, EntityMeshV774};

use super::EntitiesV774Client;
use super::hats::Hats;
use crate::v774_game::sheet::{Area, COLUMNS};

const _: () = assert!(COSMETIC_CELLS <= COLUMNS);

pub(super) fn hat_cells() -> u16 {
    Area::Hats.start()
}

/// What the own player is drawn with.
pub(super) struct Outfit {
    pub cape: CapeChoice,
    pub hat: Option<Arc<str>>,
    pub allowed: bool,
    pub hidden: bool,
}

/// The name of a cape's picture and the picture itself, a PNG.
type Picture = (Arc<str>, Arc<[u8]>);

pub struct Cosmetics {
    /// `None` in a run that measures or takes pictures.
    sync: Option<CosmeticsSync>,
    own: CapeChoice,
    pub(super) hats: Hats,
    /// A server can turn Mako's cosmetics off.
    pub(super) allowed: bool,
    /// Nick Hider hides the own skin: the own cape and hat go with it.
    pub(super) own_hidden: bool,
    /// Asks for the HD picture of a cape and gives the place that has it.
    hd: fn(CapeChoice) -> Hd,
}

pub(super) fn badge_of(allowed: bool, mako: bool, uuid: u128) -> Badge {
    if !allowed || !mako {
        Badge::None
    } else if crate::owner_badge::is_owner(uuid) {
        Badge::Owner
    } else {
        Badge::Mako
    }
}

impl Default for Cosmetics {
    fn default() -> Self {
        Self {
            sync: None,
            own: CapeChoice::NONE,
            hats: Hats::default(),
            allowed: true,
            own_hidden: false,
            hd: cosmetics::hd_worn,
        }
    }
}

impl Cosmetics {
    pub fn lend(&mut self, sync: CosmeticsSync) {
        self.sync = Some(sync);
    }

    pub fn give_back(&mut self) -> CosmeticsSync {
        self.own = CapeChoice::NONE;
        self.hats.own = None;
        self.sync.take().unwrap_or_else(CosmeticsSync::disabled)
    }

    /// Dresses the own player and gives back what it wore.
    pub(super) fn dress(&mut self, outfit: Outfit) -> Outfit {
        Outfit {
            cape: std::mem::replace(&mut self.own, outfit.cape),
            hat: std::mem::replace(&mut self.hats.own, outfit.hat),
            allowed: std::mem::replace(&mut self.allowed, outfit.allowed),
            hidden: std::mem::replace(&mut self.own_hidden, outfit.hidden),
        }
    }

    /// Once per drawn frame. `players` are those of the player list.
    pub fn update(
        &mut self,
        now: Instant,
        playing: bool,
        allowed: bool,
        own_uuid: Option<u128>,
        players: impl Iterator<Item = u128>,
    ) {
        let Some(sync) = &mut self.sync else {
            return;
        };
        self.allowed = allowed;
        self.own = cosmetics::effective();
        self.hats.own = model_cosmetics::effective_hat();
        sync.play(now, playing);
        let players = players.filter(|_| allowed);
        sync.tick(now, cosmetics::current(), own_uuid, players);
    }

    fn choice(&self, uuid: u128, own: bool) -> Option<CapeChoice> {
        if !self.allowed || own && self.own_hidden {
            return None;
        }
        if own {
            Some(self.own)
        } else {
            self.sync.as_ref()?.cape(uuid)
        }
    }

    pub fn badge_key(&self) -> (u64, bool) {
        let generation = self.sync.as_ref().map(CosmeticsSync::badge_generation);
        (generation.unwrap_or_default(), self.allowed)
    }

    pub fn badge(&self, uuid: u128, own: bool) -> Badge {
        let mako = own || self.sync.as_ref().is_some_and(|sync| sync.is_mako(uuid));
        badge_of(self.allowed, mako, uuid)
    }

    pub(super) fn mako_players(&self) -> impl Iterator<Item = u128> + '_ {
        self.sync.iter().flat_map(|sync| sync.mako_players(None))
    }

    /// The Mako cape of a player, which hides the cape of their Minecraft account.
    pub(super) fn cape(&self, uuid: u128, own: bool) -> Option<Picture> {
        self.choice(uuid, own)?.texture()
    }

    /// Where the HD picture of that cape is. Ask only for a cape that is in view.
    pub fn hd(&self, uuid: u128, own: bool) -> Hd {
        self.choice(uuid, own).map_or(Hd::None, self.hd)
    }

    /// What is worn in the pictures of the shot tool: the own player's cape (`MAKO_SHOT_CAPE=mako_beta`) and
    /// everybody's hat.
    #[cfg(feature = "dev")]
    pub fn wear_for_pictures(&mut self) {
        let item = std::env::var("MAKO_SHOT_CAPE").unwrap_or_default();
        self.own = CapeChoice::from_item(&item).unwrap_or(CapeChoice::NONE);
        self.hats.wear_for_pictures();
    }

    #[cfg(test)]
    pub(super) fn wear(&mut self, own: CapeChoice, allowed: bool) {
        self.own = own;
        self.allowed = allowed;
    }
}

impl EntitiesV774Client {
    /// The accessory quads are about to be pushed from `cell`. If that is the Mako cape of the player and
    /// it has HD art, its side seen from behind shows that. Gives `false` while the art is not there:
    /// such a cape is not drawn with its small picture.
    pub(super) fn show_hd_cape(
        &mut self,
        uuid: u128,
        cell: u16,
        brightness: f32,
        alpha: f32,
        mesh: &mut EntityMeshV774,
    ) -> bool {
        let own = self.own_profile.uuid == Some(uuid);
        if self.mako_cape(uuid, own) != Some(cell) {
            return true;
        }
        match self.cosmetics.hd(uuid, own) {
            Hd::None => true,
            Hd::Pending => false,
            Hd::Ready(index) => {
                mesh.push_hd_cape(&mut self.accessory_quads, index, brightness, alpha);
                true
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use mako_protocol::v774::configuration::{Registry, RegistryEntry};
    use mako_protocol::v774::entities::clientbound::{
        ACTION_ADD_PLAYER, PlayerInfoEntry, PlayerInfoUpdate,
    };

    use super::super::*;
    use super::*;
    use mako_render::HD_CAPES;

    const PLAYER: u128 = 11;
    const ID: i32 = 2;
    const ELYTRA: i32 = 1;
    const ALL_PARTS: i8 = 0x7f;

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

    /// A player who shows `parts` of the skin, with a cape of their Minecraft account or without.
    fn world(parts: i8, account_cape: bool, chest: Option<i32>) -> World {
        use base64::Engine;
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let registries = [
            registry("entity_type", &["player"]),
            registry("item", &["air", "elytra"]),
        ];
        world.registries =
            mako_world_v774::RegistryLookups::from_registries(&registries, &[]).unwrap();
        world.entities.spawn(&SpawnEntity {
            entity_id: ID,
            uuid: PLAYER,
            kind: 0,
            position: [4.0, 64.0, 0.0],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        let entity = world.entities.get_mut(ID).unwrap();
        entity
            .metadata
            .insert(skin_parts::META_SKIN_PARTS, EntityDataValue::Byte(parts));
        if let Some(item_id) = chest {
            let stack = Slot {
                count: 1,
                item_id,
                ..Slot::default()
            };
            entity.equipment.insert(4, stack);
        }
        let cape = r#"{"textures":{"CAPE":{"url":"http://textures.minecraft.net/texture/aa11"}}}"#;
        let textures = ProfileProperty {
            name: "textures".into(),
            value: base64::engine::general_purpose::STANDARD.encode(cape),
            signature: None,
        };
        world.players.apply_update(&PlayerInfoUpdate {
            actions: ACTION_ADD_PLAYER,
            entries: vec![PlayerInfoEntry {
                uuid: PLAYER,
                name: Some("Player".into()),
                properties: account_cape.then_some(textures).into_iter().collect(),
                ..Default::default()
            }],
        });
        world
    }

    /// The player as drawn once all pictures are there, and the pictures.
    fn drawn(world: &World, mako: CapeChoice, allowed: bool) -> (String, Vec<Image>) {
        let (_, mesh, pictures) = drawn_with(world, mako, allowed, |_| Hd::None);
        (format!("{mesh:?}"), pictures)
    }

    /// [`drawn`] when `hd` tells which capes have a place for their HD picture.
    fn drawn_with(
        world: &World,
        mako: CapeChoice,
        allowed: bool,
        hd: fn(CapeChoice) -> Hd,
    ) -> (EntitiesV774Client, EntityMeshV774, Vec<Image>) {
        let mut client = EntitiesV774Client::default();
        client.cosmetics.hd = hd;
        let (jobs, asked) = channel();
        client.textures.jobs = Some(jobs);
        client.own_profile.uuid = Some(PLAYER);
        client.cosmetics.wear(mako, allowed);
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut mesh = EntityMeshV774::default();
        let mut pictures = Vec::new();
        for _ in 0..3 {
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
            while let Ok(job) = asked.try_recv() {
                let image = match &job.source {
                    Source::Url(_) => Some(cape_cell(&Image {
                        width: 64,
                        height: 32,
                        rgba: vec![255; 64 * 32 * 4],
                    })),
                    Source::Picture(_) => load_skin(None, None, &job),
                };
                let done = Done {
                    hash: job.hash,
                    image,
                    cape: job.cape,
                };
                assert!(client.textures.done_tx.send(done).is_ok());
            }
            pictures.extend(client.textures.drain_uploads().map(|(_, image)| image));
        }
        (client, mesh, pictures)
    }

    fn beta() -> CapeChoice {
        CapeChoice::from_item("mako_beta").unwrap()
    }

    #[test]
    fn a_mako_cape_hangs_where_the_cape_of_the_account_does() {
        let (account, _) = drawn(&world(ALL_PARTS, true, None), CapeChoice::NONE, true);
        let (bare, none) = drawn(&world(ALL_PARTS, false, None), CapeChoice::NONE, true);
        assert_ne!(account, bare);
        assert!(none.is_empty());

        let (mako, pictures) = drawn(&world(ALL_PARTS, false, None), beta(), true);
        assert_eq!(mako, account);
        let (_, png) = beta().texture().unwrap();
        assert_eq!(pictures.len(), 1);
        assert_eq!(
            pictures[0].rgba,
            cape_cell(&player_cape(&png).unwrap()).rgba
        );

        // It hides the cape of the account.
        let (both, _) = drawn(&world(ALL_PARTS, true, None), beta(), true);
        assert_eq!(both, account);
    }

    #[test]
    fn a_mako_cape_is_off_with_the_cape_option_and_where_a_server_forbids_it() {
        let hidden = world(ALL_PARTS & !1, false, None);
        assert_eq!(
            drawn(&hidden, beta(), true),
            drawn(&hidden, CapeChoice::NONE, true)
        );
        let shown = world(ALL_PARTS, false, None);
        assert_eq!(
            drawn(&shown, beta(), false),
            drawn(&shown, CapeChoice::NONE, true)
        );
    }

    /// The part of the picture that wings are painted with is empty in every Mako cape.
    #[test]
    fn wings_do_not_take_the_mako_cape() {
        let world = world(ALL_PARTS, false, Some(ELYTRA));
        let (wings, _) = drawn(&world, CapeChoice::NONE, true);
        assert_eq!(drawn(&world, beta(), true).0, wings);
    }

    fn beta_in_the_last_place(choice: CapeChoice) -> Hd {
        if choice == beta() {
            Hd::Ready(HD_CAPES - 1)
        } else {
            Hd::None
        }
    }

    #[test]
    fn a_mako_cape_shows_its_hd_picture_where_the_small_one_hangs() {
        let world = world(ALL_PARTS, true, None);
        let doll = |client: &mut EntitiesV774Client| {
            let hands = PreviewHands {
                selected: 0,
                left_handed: false,
                hidden: false,
                layers: ALL_PARTS as u8,
                bare: false,
            };
            let look = mako_render::player_model::InventoryLook::new(0.0, 0.0);
            let mut mesh = EntityMeshV774::default();
            client.fill_inventory_player(&world, PLAYER, hands, look, Mat4::IDENTITY, &mut mesh);
            mesh
        };
        let (mut client, small, _) = drawn_with(&world, beta(), true, |_| Hd::None);
        let small_doll = doll(&mut client);
        let (mut client, hd, _) = drawn_with(&world, beta(), true, beta_in_the_last_place);
        let hd_doll = doll(&mut client);
        for (small, hd) in [(small, hd), (small_doll, hd_doll)] {
            assert_eq!(small.quad_count(), hd.quad_count());
            assert_ne!(format!("{small:?}"), format!("{hd:?}"));
        }
    }

    #[test]
    fn a_cape_whose_hd_picture_is_not_there_is_not_drawn_small() {
        let world = world(ALL_PARTS, false, None);
        let (_, pending, _) = drawn_with(&world, beta(), true, |_| Hd::Pending);
        let (_, bare, _) = drawn_with(&world, CapeChoice::NONE, true, |_| Hd::Pending);
        assert_eq!(pending.quad_count(), bare.quad_count());
    }

    #[test]
    fn a_cape_without_hd_art_keeps_the_small_one() {
        let world = world(ALL_PARTS, false, None);
        let other = CapeChoice::from_item("pizza_orbit").unwrap();
        let (_, mesh, _) = drawn_with(&world, other, true, beta_in_the_last_place);
        assert_eq!(format!("{mesh:?}"), drawn(&world, other, true).0);
    }

    #[test]
    fn no_hd_picture_with_the_option_off_where_a_server_forbids_it_and_on_wings() {
        for (world, allowed) in [
            (world(ALL_PARTS, true, None), false),
            (world(ALL_PARTS & !1, true, None), true),
            (world(ALL_PARTS, true, Some(ELYTRA)), true),
        ] {
            let (_, mesh, _) = drawn_with(&world, beta(), allowed, beta_in_the_last_place);
            assert_eq!(format!("{mesh:?}"), drawn(&world, beta(), allowed).0);
        }
    }

    #[test]
    fn a_cape_out_of_sight_asks_for_no_hd_picture() {
        let nobody_may_ask = |_| -> Hd { panic!("asked") };
        let winged = world(ALL_PARTS, false, Some(ELYTRA));
        drawn_with(&winged, beta(), true, nobody_may_ask);
        let mut invisible = world(ALL_PARTS, false, None);
        let entity = invisible.entities.get_mut(ID).unwrap();
        entity.metadata.insert(0, EntityDataValue::Byte(0x20));
        drawn_with(&invisible, beta(), true, nobody_may_ask);
    }
}
