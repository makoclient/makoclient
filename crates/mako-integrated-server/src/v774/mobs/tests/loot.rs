use super::*;

#[test]
fn a_baby_zombie_is_small_fast_stays_small_and_gives_twelve_experience() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
    mobs.list[0].farm = Husbandry::wild(0, true);
    let baby = &mobs.list[0];
    assert_eq!(baby.size(), (0.3, 0.975));
    assert_eq!(baby.eye_height(), 0.93);
    assert!((baby.speed() - 0.345).abs() < 1e-9);
    let grown = baby.farm.growth;
    let players = [player([0.5, ground, 30.0])];
    let mut out = MobOutput::default();
    fx.tick(&mut mobs, &players, 18000, &mut out);
    assert_eq!(mobs.list[0].farm.growth, grown, "never grows up");
    let mut swing = attacker(100);
    swing.position[1] = ground;
    let (applied, _) = mobs.player_attack(id, swing, 30.0, 1.6, &fx.items);
    assert!(applied);
    assert_eq!(points(&mobs), 12);
}

#[test]
fn loot_comes_from_the_wiki_tables() {
    let fx = Fixture::new();
    let mut mobs = quiet();
    let mut got = std::collections::HashMap::<i32, i32>::new();
    for n in 0..40 {
        let (id, _) = mobs.spawn(MobKind::Pig, [f64::from(n), 70.0, 0.5], 0.0);
        let (_, out) = mobs.player_attack(id, attacker(100), 30.0, 1.6, &fx.items);
        for drop in out.drops {
            *got.entry(drop.stack.item_id).or_default() += drop.stack.count;
            assert!((1..=3).contains(&drop.stack.count), "pork 1 to 3");
        }
    }
    let pork = i32::from(fx.items.index("minecraft:porkchop").unwrap());
    assert_eq!(got.keys().copied().collect::<Vec<_>>(), vec![pork]);
}

#[test]
fn experience_needs_a_players_hit_and_burning_cooks_the_meat() {
    let fx = Fixture::new();
    let mut mobs = quiet();
    mobs.spawn(MobKind::Pig, [0.5, 70.0, 0.5], 0.0);
    mobs.spawn(MobKind::Cow, [3.5, 70.0, 0.5], 0.0);
    let mut pig = mobs.list[0].clone();
    pig.burning = 20;
    mobs.drop_loot(&pig, &mut MobOutput::default());
    assert_eq!(mobs.orb_count(), 0, "no player touched it");
    assert_eq!(mobs.pending_loot[0].name, "minecraft:cooked_porkchop");
    let id = mobs.list[1].id;
    mobs.player_attack(id, attacker(100), 30.0, 1.6, &fx.items);
    assert!((1..=3).contains(&points(&mobs)));
}
