//! What lies on the ground in an own world while its land is not loaded, next to recordings of the real 1.8.9 server
//! (`crates/mako-difftest/traces/1.8.9-server-items`).

use mako_integrated_server::{PlayerData, SavedDrop, SavedStack, WorldSettings};

use super::*;

const TRACE: &str =
    include_str!("../../../../mako-difftest/traces/1.8.9-server-items/unloaded_land.json");
const STONE: u16 = 1;
const DIRT: u16 = 3;
const PLANKS: u16 = 5;
const SAND: u16 = 12;
const IRON_SWORD: u16 = 267;
const HOME: [f64; 3] = [8008.5, 4.0, 8.5];
const FAR_AWAY: [f64; 3] = [20_008.5, 4.0, 8.5];
const AGE_OF_OLD_PLANKS: i64 = 5800;
const DESPAWN_AGE: i64 = 6000;

/// Age, position and motion, as in the recording.
type Row = [f64; 7];

fn trace() -> serde_json::Value {
    serde_json::from_str(TRACE).unwrap()
}

fn number(value: &serde_json::Value) -> i64 {
    value.as_i64().unwrap()
}

fn rows(part: &serde_json::Value, item: u16) -> Vec<Row> {
    serde_json::from_value(part["items"][item.to_string()].clone()).unwrap()
}

fn drop(item: u16, row: &Row) -> SavedDrop {
    let [age, x, y, z, mx, my, mz] = *row;
    SavedDrop {
        position: [x, y, z],
        motion: [mx, my, mz],
        age: age as i64,
        delay: 40,
        stack: SavedStack {
            item: i64::from(item),
            count: 1,
            ..SavedStack::default()
        },
    }
}

fn remove_mobs(app: &mut App) {
    app.mobs = Mobs::seeded(crate::survival::Rng::new(1));
    app.mobs.set_spawning(false);
}

struct Rig {
    _root: tempfile::TempDir,
    saves: Saves,
    folder: String,
    app: App,
    now: Instant,
}

impl Rig {
    /// A flat world without mobs, with the render distance of the recording.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let saves = Saves::new(Some(root.path().to_path_buf()));
        let settings = WorldSettings {
            game_mode: GameMode::Creative,
            world_type: mako_integrated_server::WorldType::Flat,
            generator_options: mako_integrated_server::CLASSIC_FLAT.into(),
            ..WorldSettings::default()
        };
        let (folder, _) = saves.create("Ground", 5, settings, 0).unwrap();
        let mut app = zoom_app();
        app.game_options.render_distance = 6;
        app.game_options.far_distance = 0;
        app.menu.open_worlds();
        app.enter_world_in(&saves, &folder);
        remove_mobs(&mut app);
        let now = app.last_logic;
        let mut rig = Self {
            _root: root,
            saves,
            folder,
            app,
            now,
        };
        rig.go(HOME);
        rig
    }

    /// Puts the player there and lets the land unload and load before the next tick.
    fn go(&mut self, to: [f64; 3]) {
        self.app.sim.spawn(to[0], to[1], to[2], 0.0, 0.0);
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            self.app.poll_practice(false);
            if self.app.sandbox.as_ref().unwrap().settled() {
                return;
            }
            assert!(Instant::now() < deadline, "the land never arrived");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn steps(&mut self, count: i64, millis: u64) {
        for _ in 0..count {
            self.now += Duration::from_millis(millis);
            self.app.background_logic(self.now);
        }
    }

    fn ticks(&mut self, count: i64) {
        self.steps(count, 50);
    }

    /// Many ticks, ten of them in one step.
    fn long_wait(&mut self, count: i64) {
        self.steps(count / 10, 500);
    }

    fn reopen(&mut self) {
        self.app.leave_game(Page::Title);
        self.app.menu.open_worlds();
        self.app.enter_world_in(&self.saves, &self.folder);
        remove_mobs(&mut self.app);
        self.now = self.app.last_logic;
    }

    fn put(&mut self, drops: Vec<SavedDrop>) {
        let data = PlayerData {
            drops,
            ..PlayerData::default()
        };
        let survival = self.app.survival.as_mut().unwrap();
        survival.restore(&mut self.app.world, &data);
    }

    fn player_data(&self) -> PlayerData {
        let p = &self.app.sim.player;
        let survival = self.app.survival.as_ref().unwrap();
        survival.snapshot(&self.app.world, [p.x, p.y, p.z], |id| {
            self.app.projectiles.dropped_flight(id)
        })
    }

    /// What a save at this moment holds of the item.
    fn saved(&self, item: u16) -> Option<SavedDrop> {
        self.player_data()
            .drops
            .into_iter()
            .find(|drop| drop.stack.item == i64::from(item))
    }

    fn age(&self, item: u16) -> Option<i64> {
        self.saved(item).map(|drop| drop.age)
    }

    fn id(&self, item: u16) -> Option<i32> {
        self.app.world.entities.iter().find_map(|(id, entity)| {
            let held = entity.equipment[mako_world::SLOT_HELD].as_ref()?;
            (held.item == item).then_some(*id)
        })
    }

    fn place(&self, item: u16) -> Option<[f64; 3]> {
        self.app.projectiles.dropped_position(self.id(item)?)
    }

    fn drawn(&self, item: u16) -> [f64; 3] {
        let id = self.id(item).expect("the item is not in the world");
        self.app.projectiles.sample(id).unwrap().position
    }

    fn orbs(&self) -> Vec<[f64; 3]> {
        self.app
            .world
            .entities
            .iter()
            .filter(|(_, entity)| matches!(entity.kind, mako_world::EntityKind::XpOrb { .. }))
            .filter_map(|(id, _)| self.app.projectiles.dropped_position(*id))
            .collect()
    }

    fn award(&mut self, at: [f64; 3], amount: i32) {
        let survival = self.app.survival.as_mut().unwrap();
        survival.award_experience(&mut self.app.world, at, amount);
    }

    fn is_loaded(&self, at: [f64; 3]) -> bool {
        let pos = mako_world::ColumnPos {
            x: (at[0].floor() as i32) >> 4,
            z: (at[2].floor() as i32) >> 4,
        };
        self.app.world.column(pos).is_some()
    }

    /// Whether the item is where the real server had it at the same age. Says how many rows were compared.
    fn follow(&mut self, item: u16, real: &[Row], until: i64, reach: f64) -> usize {
        let mut compared = 0;
        loop {
            let age = self.age(item).expect("the item is gone");
            if let Some(row) = real.iter().find(|row| row[0] as i64 == age) {
                let ours = self.place(item).expect("the item is not in the world");
                for axis in 0..3 {
                    assert!(
                        (ours[axis] - row[1 + axis]).abs() <= reach,
                        "item {item} at age {age}: ours {ours:?}, real {:?}",
                        &row[1..4]
                    );
                }
                compared += 1;
            }
            if age >= until {
                return compared;
            }
            self.ticks(1);
            assert_eq!(self.age(item), Some(age + 1), "item {item} stands still");
        }
    }
}

#[test]
fn items_in_unloaded_land_wait_where_they_were_like_on_the_real_server() {
    let trace = trace();
    let part = &trace["unload"];
    let left = number(&part["left_at_age"]);
    let mut rig = Rig::new();
    let items = [STONE, DIRT, SAND];
    let real = items.map(|item| rows(part, item));
    rig.put(
        items
            .iter()
            .zip(&real)
            .map(|(item, rows)| drop(*item, &rows[0]))
            .collect(),
    );
    rig.ticks(1);
    assert!(rig.follow(DIRT, &real[1], left, 1e-9) > 30);
    let before = items.map(|item| rig.place(item).unwrap());

    rig.go(FAR_AWAY);
    assert!(before.iter().all(|at| !rig.is_loaded(*at)));
    rig.ticks(number(&part["ticks_away"]));
    rig.go(HOME);
    rig.ticks(1);

    for (item, rows) in items.iter().zip(&real) {
        let next = rows.iter().find(|row| row[0] as i64 == left + 1);
        let at = next.unwrap_or(&rows[0]);
        let ours = rig.place(*item);
        assert!(
            ours.is_some_and(|ours| (0..3).all(|axis| (ours[axis] - at[1 + axis]).abs() < 1e-9)),
            "item {item} after the return: ours {ours:?}, real {:?}",
            &at[1..4]
        );
    }
    let landed = real[1].last().unwrap()[0] as i64;
    assert_eq!(rig.follow(DIRT, &real[1], landed, 1e-9), 14);
    assert!(rig.follow(SAND, &real[2], landed, 1e-9) > 0);
}

#[test]
fn the_despawn_timer_stands_still_in_unloaded_land() {
    let trace = trace();
    let part = &trace["unload"];
    let left = number(&part["left_at_age"]);
    let mut rig = Rig::new();
    rig.put(vec![drop(PLANKS, &rows(part, PLANKS)[0])]);
    rig.ticks(left);
    assert_eq!(rig.age(PLANKS), Some(AGE_OF_OLD_PLANKS + left));
    rig.go(FAR_AWAY);
    rig.ticks(number(&part["ticks_away"]));
    assert_eq!(rig.age(PLANKS), Some(AGE_OF_OLD_PLANKS + left));
    rig.go(HOME);
    rig.ticks(1);
    assert_eq!(rig.age(PLANKS), Some(AGE_OF_OLD_PLANKS + left + 1));
    rig.ticks(DESPAWN_AGE - AGE_OF_OLD_PLANKS - left - 2);
    assert_eq!(rig.age(PLANKS), Some(DESPAWN_AGE - 1));
    rig.ticks(1);
    assert_eq!(rig.age(PLANKS), None);
}

#[test]
fn experience_orbs_wait_in_unloaded_land() {
    let mut rig = Rig::new();
    rig.award([8018.5, 4.0, 20.5], 1);
    rig.ticks(134);
    let before = rig.orbs();
    assert_eq!(before.len(), 1);
    rig.go(FAR_AWAY);
    rig.long_wait(DESPAWN_AGE + 100);
    rig.go(HOME);
    rig.ticks(1);
    assert_eq!(rig.orbs(), before);
}

#[test]
fn a_closed_world_keeps_what_lies_in_unloaded_land_as_it_was() {
    let trace = trace();
    let part = &trace["unload"];
    let left = number(&part["left_at_age"]);
    let mut rig = Rig::new();
    let items = [STONE, DIRT, SAND];
    let real = items.map(|item| rows(part, item));
    rig.put(
        items
            .iter()
            .zip(&real)
            .map(|(item, rows)| drop(*item, &rows[0]))
            .collect(),
    );
    rig.ticks(left);
    rig.go(FAR_AWAY);
    rig.ticks(number(&part["ticks_away"]));
    for item in items {
        let real: Row = serde_json::from_value(part["saved"][item.to_string()].clone()).unwrap();
        let ours = rig.saved(item).expect("the item is not saved");
        assert_eq!(ours.age, real[0] as i64, "age of item {item}");
        for axis in 0..3 {
            // Our entities count in 1/32 of a block and 1/8000 of a block per tick.
            assert!(
                (ours.position[axis] - real[1 + axis]).abs() <= 1.0 / 32.0
                    && (ours.motion[axis] - real[4 + axis]).abs() <= 1.0 / 8000.0,
                "item {item}: saved {ours:?}, real {real:?}"
            );
        }
    }
    rig.reopen();
    rig.ticks(100);
    rig.go(HOME);
    rig.ticks(1);
    assert_eq!(rig.age(DIRT), Some(left + 1));
    let landed = real[1].last().unwrap()[0] as i64;
    assert_eq!(rig.follow(DIRT, &real[1], landed, 0.1), 14);
}

#[test]
fn an_item_that_flies_to_the_edge_of_the_loaded_land_waits_there() {
    let trace = trace();
    let real = rows(&trace["edge"], PLANKS);
    let mut rig = Rig::new();
    rig.go([4008.5, 4.0, 8.5]);
    rig.put(vec![drop(
        PLANKS,
        &[0.0, 4070.5, 200.0, 40.5, 1.0, 0.0, 0.0],
    )]);
    rig.ticks(200);
    let waits = &real[0];
    assert_eq!(rig.age(PLANKS), Some(waits[0] as i64));
    let drawn = rig.drawn(PLANKS);
    for _ in 0..3 {
        rig.steps(1, 20);
        assert_eq!(rig.drawn(PLANKS), drawn, "it trembles between two places");
    }
    rig.steps(1, 40);
    rig.go([4056.5, 4.0, 8.5]);
    let last = real.last().unwrap()[0] as i64;
    assert!(rig.follow(PLANKS, &real, last, 1e-9) > 20);
}

#[test]
fn an_item_stops_as_soon_as_the_player_is_too_far_away() {
    let trace = trace();
    let step = &trace["step"];
    let mut rig = Rig::new();
    rig.go([4008.5, 4.0, 8.5]);
    let places = [(STONE, "-64"), (DIRT, "-48"), (SAND, "48"), (PLANKS, "64")];
    let at = |offset: &str| 4008.5 + offset.parse::<f64>().unwrap();
    rig.put(
        places
            .iter()
            .map(|(item, offset)| drop(*item, &[0.0, at(offset), 4.0, 8.5, 0.0, 0.0, 0.0]))
            .collect(),
    );
    rig.ticks(number(&step["ticks_before"]));
    for (item, offset) in places {
        let real = number(&step["ages_before"][offset]);
        assert_eq!(rig.age(item), Some(real), "{offset} blocks away, before");
    }
    rig.go([3992.5, 4.0, 8.5]);
    rig.ticks(number(&step["ticks_after"]));
    for (item, offset) in places {
        let real = number(&step["ages_after"][offset]);
        assert_eq!(rig.age(item), Some(real), "{offset} blocks away, after");
    }
}

#[test]
fn waiting_orbs_leave_room_for_new_ones() {
    let mut rig = Rig::new();
    for _ in 0..600 {
        rig.award([8028.5, 4.0, 20.5], 1);
    }
    rig.ticks(20);
    rig.go(FAR_AWAY);
    rig.ticks(1);
    rig.award([20_020.5, 4.0, 20.5], 1);
    rig.ticks(1);
    let near = rig.orbs().iter().filter(|at| at[0] > 20_000.0).count();
    assert_eq!(near, 1);
}

#[test]
fn a_save_keeps_far_items_behind_many_near_ones() {
    let mut rig = Rig::new();
    let sword = |x: f64| drop(IRON_SWORD, &[0.0, x, 4.0, 40.5, 0.0, 0.0, 0.0]);
    let far = drop(DIRT, &[0.0, 8028.5, 4.0, 8.5, 0.0, 0.0, 0.0]);
    rig.put(vec![far]);
    rig.ticks(1);
    rig.go(FAR_AWAY);
    for part in 0..3 {
        rig.put(
            (0..100)
                .map(|i| sword(20_020.5 + f64::from(part * 100 + i) * 0.1))
                .collect(),
        );
    }
    rig.ticks(1);
    rig.reopen();
    assert_eq!(rig.player_data().drops.len(), 301);
    assert!(rig.saved(DIRT).is_some());
}

/// However the player jumps about and changes the render distance: an item of some age is where it
/// was at that age when nobody moved, and there is one of each.
#[test]
fn teleports_and_new_render_distances_neither_lose_nor_double_anything() {
    let items = [(STONE, 0.0), (DIRT, 40.0), (SAND, -62.0), (PLANKS, 56.0)];
    let thrown = || {
        items
            .iter()
            .map(|(item, x)| drop(*item, &[0.0, 8008.5 + x, 60.0, 8.5, 0.2, 0.1, 0.05]))
            .collect::<Vec<_>>()
    };
    let mut calm = Rig::new();
    calm.put(thrown());
    let mut flight = Vec::new();
    for _ in 0..200 {
        calm.ticks(1);
        flight.push(items.map(|(item, _)| calm.place(item).unwrap()));
    }
    assert!(items.iter().all(|(item, _)| calm.age(*item) == Some(200)));

    let mut rig = Rig::new();
    rig.put(thrown());
    rig.award([8010.5, 4.0, 24.5], 1);
    let check = |rig: &Rig| {
        assert_eq!(rig.player_data().drops.len(), items.len());
        assert_eq!(rig.app.world.entities.len(), items.len() + 1);
        assert_eq!(rig.orbs().len(), 1);
        for (index, (item, _)) in items.iter().enumerate() {
            let age = rig.age(*item).unwrap() as usize;
            if age > 0 {
                let place = rig.place(*item);
                assert_eq!(
                    place,
                    Some(flight[age - 1][index]),
                    "item {item}, age {age}"
                );
            }
        }
    };
    let stops = [8008.5, 8060.5, 20_008.5, 8088.5, 7940.5, 8008.5];
    for (round, view) in [6, 2, 8, 3, 2, 6].into_iter().enumerate() {
        rig.app.game_options.render_distance = view;
        for (stop, x) in stops.into_iter().enumerate() {
            if (round + stop) % 2 == 0 {
                rig.go([x, 4.0, 8.5]);
            } else {
                // The land comes while the game goes on.
                rig.app.sim.spawn(x, 4.0, 8.5, 0.0, 0.0);
            }
            for _ in 0..4 {
                rig.ticks(1);
                check(&rig);
            }
        }
    }
    rig.app.game_options.render_distance = 6;
    rig.go(HOME);
    for _ in 0..50 {
        rig.ticks(1);
        check(&rig);
    }
    assert!(items.iter().all(|(item, _)| rig.age(*item) > Some(50)));
}

#[test]
fn with_far_terrain_the_exact_distance_counts() {
    let mut rig = Rig::new();
    rig.app.game_options.render_distance = 2;
    rig.app.game_options.exact_distance = 6;
    rig.app.game_options.far_distance = 32;
    rig.go(HOME);
    let at = |x: f64| [0.0, HOME[0] + x, 4.0, 8.5, 0.0, 0.0, 0.0];
    rig.put(vec![drop(DIRT, &at(64.0)), drop(STONE, &at(80.0))]);
    rig.ticks(10);
    assert_eq!(rig.age(DIRT), Some(10));
    assert_eq!(rig.age(STONE), Some(0));
}

#[test]
fn on_a_server_items_and_orbs_move_without_any_land() {
    let mut app = zoom_app();
    assert!(app.sandbox.is_none());
    let pos = mako_world::FixedPos {
        x: 9000 * 32,
        y: 80 * 32,
        z: 16,
    };
    let item = mako_world::EntityKind::Object {
        kind: mako_world::OBJECT_ITEM,
        data: 1,
    };
    for (id, kind) in [(1, item), (2, mako_world::EntityKind::XpOrb { count: 3 })] {
        let entity = mako_world::Entity::new(kind, pos, 0, 0);
        assert!(app.world.entities.spawn(id, entity));
    }
    app.projectiles.sync(&app.world.entities);
    for _ in 0..3 {
        let before = [1, 2].map(|id| app.projectiles.dropped_position(id).unwrap()[1]);
        app.advance_loose(0.05);
        for (id, before) in [1, 2].into_iter().zip(before) {
            let now = app.projectiles.dropped_position(id).unwrap()[1];
            assert!(now < before, "entity {id} stands still at {now}");
        }
    }
}
