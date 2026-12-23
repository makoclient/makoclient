use mako_render::{ARMOUR_SLOTS, ArmPose, Armour, HeadItem, HeldItem};
use mako_world::item_data::{ITEM_BOW, ITEM_SKULL, armour_material, is_sword};
use mako_world::{EQUIPMENT_SLOTS, Inventory, SLOT_HELD, Worn};

use crate::hand::{self, ITEM_FISHING_ROD};
use crate::items::ItemIcons;

const PLAYER_ARMOUR_FIRST_SLOT: usize = 5;
const PLAYER_ARMOUR_LAST_SLOT: usize = 8;

pub fn armour_from(equipment: &[Option<Worn>; EQUIPMENT_SLOTS]) -> [Option<Armour>; ARMOUR_SLOTS] {
    std::array::from_fn(|index| {
        let worn = equipment.get(index + 1)?.as_ref()?;
        let material = armour_material(worn.item, index + 1)?;
        Some(Armour {
            material,
            dye: worn.dye,
            enchanted: worn.enchanted,
        })
    })
}

const HEAD_SLOT: usize = 4;
pub fn head_item<'a>(
    icons: &'a ItemIcons,
    equipment: &[Option<Worn>; EQUIPMENT_SLOTS],
) -> Option<HeadItem<'a>> {
    let worn = equipment[HEAD_SLOT].as_ref()?;
    let skull = worn.item == ITEM_SKULL;
    let block = (1..256).contains(&worn.item) && armour_material(worn.item, HEAD_SLOT).is_none();
    let held = (skull || block)
        .then(|| icons.held(worn))
        .flatten()
        .filter(|held| held.model.block)?;
    Some(HeadItem { held, skull })
}

pub fn arm_pose(held: Option<&Worn>, using: bool) -> ArmPose {
    match held {
        None => ArmPose::Empty,
        Some(worn) if using && is_sword(worn.item) => ArmPose::Blocking,
        Some(worn) if using && worn.item == ITEM_BOW => ArmPose::Bow,
        Some(_) => ArmPose::Holding,
    }
}

/// Where the head of a sleeper points, by the state of the bed.
pub fn bed_head(meta: u16) -> [f32; 2] {
    match meta & 3 {
        0 => [0.0, 1.0],
        1 => [-1.0, 0.0],
        2 => [0.0, -1.0],
        _ => [1.0, 0.0],
    }
}

/// What a player shows in the hand. `drawn`: ticks since they began to use it. With a line out it
/// is always a plain rod.
pub fn in_hand<'a>(
    icons: &'a ItemIcons,
    worn: Option<&Worn>,
    drawn: Option<f32>,
    casting: bool,
) -> Option<HeldItem<'a>> {
    let worn = worn?;
    match drawn {
        _ if casting => icons.held_named(hand::ROD_CAST_MODEL, &Worn::plain(ITEM_FISHING_ROD)),
        Some(drawn) if worn.item == ITEM_BOW => icons.held_named(hand::bow_model(drawn), worn),
        _ => icons.held(worn),
    }
}

pub fn own_equipment(inventory: &Inventory) -> [Option<Worn>; EQUIPMENT_SLOTS] {
    let mut equipment = [const { None }; EQUIPMENT_SLOTS];
    equipment[SLOT_HELD] = inventory.held().map(Worn::from_stack);
    for slot in PLAYER_ARMOUR_FIRST_SLOT..=PLAYER_ARMOUR_LAST_SLOT {
        let worn = inventory.slot(slot).map(Worn::from_stack);
        equipment[PLAYER_ARMOUR_LAST_SLOT + 1 - slot] = worn;
    }
    equipment
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::ItemStack;

    #[test]
    fn armour_needs_the_right_item_in_the_right_slot() {
        let mut equipment = [const { None }; EQUIPMENT_SLOTS];
        equipment[4] = Some(Worn::plain(310));
        equipment[3] = Some(Worn::plain(311));
        equipment[2] = Some(Worn::plain(311));
        equipment[1] = Some(Worn::plain(276));
        equipment[SLOT_HELD] = Some(Worn::plain(310));
        let armour = armour_from(&equipment);
        assert_eq!(armour[3].map(|a| a.material), Some(3));
        assert_eq!(armour[2].map(|a| a.material), Some(3));
        assert!(armour[1].is_none());
        assert!(armour[0].is_none());
    }

    #[test]
    fn dye_reaches_leather_armour() {
        let mut equipment = [const { None }; EQUIPMENT_SLOTS];
        let mut cap = ItemStack::new(298, 1, 0);
        cap.dye = Some(0x3366cc);
        equipment[4] = Some(Worn::from_stack(&cap));
        assert_eq!(armour_from(&equipment)[3].unwrap().dye, Some(0x3366cc));
    }

    #[test]
    fn arm_poses_follow_the_held_item_and_use() {
        let sword = Worn::plain(276);
        let bow = Worn::plain(ITEM_BOW);
        let apple = Worn::plain(260);
        assert_eq!(arm_pose(None, true), ArmPose::Empty);
        assert_eq!(arm_pose(Some(&sword), false), ArmPose::Holding);
        assert_eq!(arm_pose(Some(&sword), true), ArmPose::Blocking);
        assert_eq!(arm_pose(Some(&bow), true), ArmPose::Bow);
        assert_eq!(arm_pose(Some(&bow), false), ArmPose::Holding);
        assert_eq!(arm_pose(Some(&apple), true), ArmPose::Holding);
    }

    #[test]
    fn the_own_equipment_comes_from_hotbar_and_armour_slots() {
        let mut inventory = Inventory::default();
        inventory.set_slot(36, Some(ItemStack::new(276, 1, 0)));
        inventory.set_slot(5, Some(ItemStack::new(310, 1, 0)));
        inventory.set_slot(6, Some(ItemStack::new(311, 1, 0)));
        inventory.set_slot(7, Some(ItemStack::new(312, 1, 0)));
        inventory.set_slot(8, Some(ItemStack::new(313, 1, 0)));
        inventory.select(0);
        let equipment = own_equipment(&inventory);
        assert_eq!(equipment[SLOT_HELD].as_ref().map(|w| w.item), Some(276));
        assert_eq!(equipment[4].as_ref().map(|w| w.item), Some(310));
        assert_eq!(equipment[3].as_ref().map(|w| w.item), Some(311));
        assert_eq!(equipment[2].as_ref().map(|w| w.item), Some(312));
        assert_eq!(equipment[1].as_ref().map(|w| w.item), Some(313));
        let armour = armour_from(&equipment);
        assert!(armour.iter().all(|a| a.map(|a| a.material) == Some(3)));
        assert_eq!(
            own_equipment(&Inventory::default()),
            [const { None }; EQUIPMENT_SLOTS]
        );
    }
}
