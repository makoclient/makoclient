//! What a smithing table makes, and what the piece keeps.

use mako_protocol::v774::containers::SlotDisplay;
use mako_protocol::v774::recipe_book::{RecipeBookEntry, RecipeDisplay};
use mako_protocol::v774::slot::{ArmorTrim, RegistryHolder};
use mako_world_v774::menu_click::MODE_SWAP;

use super::super::super::super::stations::smithing::with_patterns;
use super::replay::{TO_THE_END, plays_like_the_real_one};
use super::*;

/// The level event of a taken result; the client plays the sound.
const SMITHED: i32 = 1044;
/// Numbers of the registries the server sends: their names sorted.
const SHARPNESS: i32 = 33;
const COAST: i32 = 1;
const DUNE: i32 = 2;
const GOLD: i32 = 4;
const IRON: i32 = 5;

fn trim(pattern: i32, material: i32) -> DataComponent {
    DataComponent::Trim(Box::new(ArmorTrim {
        material: RegistryHolder::Registry(material),
        pattern: RegistryHolder::Registry(pattern),
    }))
}

/// Puts template, piece and material in; returns what lies in the result slot.
fn smith(seat: &mut Seat, template: &str, piece: &Slot, material: &str) -> Slot {
    let (template, material) = (seat.stack(template, 2), seat.stack(material, 2));
    let stacks = [template, piece.clone(), material];
    seat.give((HOTBAR..).zip(stacks));
    seat.open();
    for slot in 0..3 {
        seat.click(31 + slot, LEFT, MODE_PICKUP);
        seat.click(slot, LEFT, MODE_PICKUP);
    }
    seat.ask();
    assert!(seat.slots[..3].iter().all(|slot| !slot.is_empty()));
    seat.slots[3].clone()
}

#[test]
fn a_smithing_table_works_like_the_real_one() {
    let scenes = [
        ("m1_smithing", 129),
        ("m2_trim", TO_THE_END),
        ("m3_full_template", TO_THE_END),
    ];
    plays_like_the_real_one(SMITHING, &scenes);
}

/// Answers of the real server (scene `smith`): only the item changes, every component stays, also the
/// damage as it is and a `max_damage` of its own.
#[test]
fn an_upgraded_piece_keeps_all_its_data() {
    let data = [
        vec![
            DataComponent::CustomData(Nbt::Compound(vec![("a".into(), Nbt::Int(1))])),
            DataComponent::Damage(100),
            DataComponent::CustomName(Nbt::String("Mine".into())),
            DataComponent::Lore(vec![Nbt::String("one".into())]),
            DataComponent::Rarity(3),
            DataComponent::Enchantments(vec![(SHARPNESS, 3), (41, 1)]),
            DataComponent::RepairCost(7),
        ],
        vec![
            DataComponent::MaxDamage(77),
            DataComponent::Damage(70),
            DataComponent::Unbreakable,
        ],
        vec![DataComponent::MaxDamage(3000), DataComponent::Damage(2900)],
        vec![DataComponent::Damage(1560)],
    ];
    for added in data {
        let mut seat = Seat::at(SMITHING);
        let mut sword = seat.with("diamond_sword", 1, added.clone());
        // Something taken away stays away.
        sword.removed = vec![29];
        let made = smith(
            &mut seat,
            "netherite_upgrade_smithing_template",
            &sword,
            "netherite_ingot",
        );
        let wanted = Slot {
            item_id: seat.stack("netherite_sword", 1).item_id,
            ..sword
        };
        assert_eq!(made, wanted);
    }
    let mut seat = Seat::at(SMITHING);
    let added = vec![DataComponent::Damage(9), trim(COAST, GOLD)];
    let plate = seat.with("diamond_chestplate", 1, added.clone());
    let made = smith(
        &mut seat,
        "netherite_upgrade_smithing_template",
        &plate,
        "netherite_ingot",
    );
    assert_eq!(made, seat.with("netherite_chestplate", 1, added));
}

/// Three full slots that give nothing set the number 0 to 1: the client shows the crossed out arrow.
#[test]
fn a_trim_replaces_another_but_not_itself() {
    for (before, material, after) in [
        (None, "iron_ingot", Some((COAST, IRON))),
        (Some((COAST, IRON)), "gold_ingot", Some((COAST, GOLD))),
        (Some((DUNE, GOLD)), "gold_ingot", Some((COAST, GOLD))),
        (Some((COAST, GOLD)), "gold_ingot", None),
    ] {
        let mut seat = Seat::at(SMITHING);
        let worn = |trims: Option<(i32, i32)>| {
            let trims = trims.map(|(pattern, material)| trim(pattern, material));
            [DataComponent::Damage(3)]
                .into_iter()
                .chain(trims)
                .collect::<Vec<_>>()
        };
        let boots = seat.with("iron_boots", 1, worn(before));
        let made = smith(
            &mut seat,
            "coast_armor_trim_smithing_template",
            &boots,
            material,
        );
        match after {
            Some(after) => assert_eq!(made, seat.with("iron_boots", 1, worn(Some(after)))),
            None => assert!(made.is_empty()),
        }
        assert_eq!(seat.numbers[&0], i16::from(after.is_none()));
        seat.click(2, LEFT, MODE_QUICK_MOVE);
        seat.ask();
        assert!(seat.slots[3].is_empty());
        assert_eq!(seat.numbers[&0], 0, "one slot is empty again");
    }
    let mut seat = Seat::at(SMITHING);
    let sword = seat.stack("diamond_sword", 1);
    assert!(
        smith(
            &mut seat,
            "netherite_upgrade_smithing_template",
            &sword,
            "iron_ingot"
        )
        .is_empty()
    );
    assert_eq!(seat.numbers[&0], 1);
}

#[test]
fn taking_the_piece_is_heard_and_uses_up_one_of_each() {
    let (x, z) = AT;
    for (button, mode) in [
        (LEFT, MODE_PICKUP),
        (LEFT, MODE_QUICK_MOVE),
        (4, 2),
        (RIGHT, 4),
    ] {
        let mut seat = Seat::at(SMITHING);
        let sword = seat.stack("diamond_sword", 1);
        smith(
            &mut seat,
            "netherite_upgrade_smithing_template",
            &sword,
            "netherite_ingot",
        );
        seat.told.clear();
        seat.click(3, button, mode);
        let y = seat.server.y;
        let heard: Vec<_> = seat
            .told
            .iter()
            .filter(|told| matches!(told, Told::Event(..)))
            .collect();
        assert_eq!(
            heard,
            [&Told::Event(SMITHED, BlockPos { x, y, z })],
            "mode {mode}"
        );
        seat.ask();
        let counts: Vec<i32> = seat.slots[..4].iter().map(|slot| slot.count).collect();
        assert_eq!(counts, [1, 0, 1, 0], "mode {mode}");
    }
}

/// What a real client has to know to put anything in: which items each slot takes.
#[test]
fn a_client_is_told_what_the_slots_take() {
    let seat = Seat::at(SMITHING);
    let sets = &seat.recipes.as_ref().unwrap().property_sets;
    for (name, items) in [
        (
            "minecraft:smithing_template",
            vec![
                "netherite_upgrade_smithing_template",
                "coast_armor_trim_smithing_template",
            ],
        ),
        (
            "minecraft:smithing_base",
            vec![
                "diamond_sword",
                "diamond_chestplate",
                "iron_boots",
                "iron_helmet",
            ],
        ),
        (
            "minecraft:smithing_addition",
            vec!["netherite_ingot", "gold_ingot", "iron_ingot"],
        ),
    ] {
        let set = sets.iter().find(|set| set.name == name);
        let mut sent = set.unwrap_or_else(|| panic!("no {name}")).items.clone();
        let mut wanted: Vec<i32> = items
            .iter()
            .map(|item| seat.stack(item, 1).item_id)
            .collect();
        sent.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(sent, wanted, "{name}");
    }
}

/// Nothing is used up for a piece that has no place, and it can still be taken with the cursor.
#[test]
fn a_piece_that_finds_no_room_stays_at_the_table() {
    let mut seat = Seat::at(SMITHING);
    let sword = seat.stack("diamond_sword", 1);
    let made = smith(
        &mut seat,
        "netherite_upgrade_smithing_template",
        &sword,
        "netherite_ingot",
    );
    let dirt = seat.stack("dirt", 64);
    seat.give((FIRST_OWN..OFF_HAND).map(|slot| (slot, dirt.clone())));
    seat.ask();
    let before = seat.slots.clone();
    seat.told.clear();
    for (button, mode) in [(LEFT, MODE_QUICK_MOVE), (3, MODE_SWAP)] {
        seat.click(3, button, mode);
        seat.ask();
        assert_eq!(seat.slots, before, "mode {mode}");
        assert!(
            seat.told
                .iter()
                .all(|told| !matches!(told, Told::Event(..)))
        );
    }
    seat.click(3, LEFT, MODE_PICKUP);
    // The client had not heard yet that the table is empty.
    let (container_id, state_id) = (seat.window, seat.state - 1);
    seat.send(&ent_sb::ContainerClick {
        container_id,
        state_id,
        slot: 3,
        button: LEFT,
        mode: MODE_PICKUP,
        changed_slots: Vec::new(),
        cursor: None,
    });
    assert_eq!(seat.cursor, made, "once");
    assert!(seat.slots[1].is_empty() && seat.slots[3].is_empty());
}

/// The recipes name the pattern of a trim; the client needs its number.
#[test]
fn the_recipe_book_shows_trims_by_the_number_of_their_pattern() {
    let seat = Seat::at(SMITHING);
    let config = &seat.server.state.config;
    let patterns = |config: &ServerConfig| {
        let entries = with_patterns(config.recipes.entries(0), config);
        let pattern = |entry: &RecipeBookEntry| match &entry.display {
            RecipeDisplay::Smithing {
                result: SlotDisplay::SmithingTrim { pattern, .. },
                ..
            } => Some(pattern.clone()),
            _ => None,
        };
        (
            entries.len(),
            entries.iter().filter_map(pattern).collect::<Vec<_>>(),
        )
    };
    let all = config.recipes.len();
    assert_eq!(
        patterns(config),
        (all, vec![RegistryHolder::Registry(COAST)])
    );
    let without = ServerConfig {
        data: None,
        ..ServerConfig::clone(config)
    };
    assert_eq!(patterns(&without), (all - 1, Vec::new()));
}
