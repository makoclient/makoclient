use mako_mods::OldAnimations;
use mako_physics::UseTicks;
use mako_render::first_person::{Bobbing, HandPose, HandStyle, HandUse};
use mako_world::Worn;
use mako_world::item_data::{ITEM_BOW, is_sword, max_damage};

const EQUIP_STEP: f32 = 0.4;
const EQUIP_SWAP: f32 = 0.1;
const CONTINUOUS_USE_LIMIT: i32 = 1000;
const BOW_PULL_SMALL: f32 = 13.0;
const BOW_PULL_LARGE: f32 = 18.0;
const SWAY_CHASE: f32 = 0.5;
pub(crate) const ITEM_FISHING_ROD: u16 = 346;
pub const ROD_CAST_MODEL: &str = "fishing_rod_cast";

#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
    pub slot: u8,
    pub worn: Worn,
}

fn same_item(a: &Option<Carried>, b: &Option<Carried>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.slot == b.slot
                && a.worn.item == b.worn.item
                && (max_damage(a.worn.item) > 0 || a.worn.damage == b.worn.damage)
                && a.worn.enchanted == b.worn.enchanted
                && a.worn.dye == b.worn.dye
                && a.worn.banner == b.worn.banner
                && a.worn.skull_owner == b.worn.skull_owner
        }
        _ => false,
    }
}

/// The Smooth item swap mod: `speed` scales how fast the item dips and rises (1.0 = vanilla), `depth` how far it
/// dips (1.0 = all the way down), and the dip follows an ease-in-out curve instead of straight steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwapStyle {
    pub speed: f32,
    pub depth: f32,
}

/// Smoothstep: starts and ends slowly, so the item never jerks at the top or the bottom of the dip.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Debug, Clone, Default)]
pub struct HandState {
    swap: Option<SwapStyle>,
    shown: Option<Carried>,
    previous: f32,
    current: f32,
    look: [f32; 2],
    arm: [[f32; 2]; 2],
    arm_ready: bool,
}

fn wrap_degrees(angle: f32) -> f32 {
    angle - (angle / 360.0).round() * 360.0
}

impl HandState {
    pub fn set_look(&mut self, yaw: f32, pitch: f32) {
        self.look = [yaw, pitch];
        if !self.arm_ready {
            self.arm = [self.look; 2];
            self.arm_ready = true;
        }
    }

    pub fn tick(&mut self, carried: Option<Carried>) {
        self.previous = self.current;
        self.arm[0] = self.arm[1];
        self.arm[1][0] += wrap_degrees(self.look[0] - self.arm[1][0]) * SWAY_CHASE;
        self.arm[1][1] += (self.look[1] - self.arm[1][1]) * SWAY_CHASE;
        let target = if same_item(&self.shown, &carried) {
            1.0
        } else {
            0.0
        };
        let step = EQUIP_STEP * self.swap.map_or(1.0, |s| s.speed);
        self.current += (target - self.current).clamp(-step, step);
        if self.current < EQUIP_SWAP {
            self.shown = carried;
        }
    }

    pub fn reset(&mut self) {
        *self = Self {
            swap: self.swap,
            ..Self::default()
        };
    }

    /// Turns the Smooth item swap mod on (`Some`) or off.
    pub fn set_swap(&mut self, swap: Option<SwapStyle>) {
        self.swap = swap;
    }

    /// How far the item is lowered as drawn: the vanilla value, or eased and scaled by the Smooth item swap mod.
    pub fn drawn_lowered(&self, partial: f32) -> f32 {
        let lowered = self.lowered(partial);
        match self.swap {
            Some(swap) => ease(lowered) * swap.depth,
            None => lowered,
        }
    }

    pub fn pitch(&self) -> f32 {
        self.look[1]
    }

    pub fn sway(&self, partial: f32) -> [f32; 2] {
        let yaw = self.arm[0][0] + wrap_degrees(self.arm[1][0] - self.arm[0][0]) * partial;
        let pitch = self.arm[0][1] + (self.arm[1][1] - self.arm[0][1]) * partial;
        [self.look[1] - pitch, wrap_degrees(self.look[0] - yaw)]
    }

    pub fn lowered(&self, partial: f32) -> f32 {
        1.0 - (self.previous + (self.current - self.previous) * partial)
    }

    pub fn shown(&self) -> Option<&Worn> {
        self.shown.as_ref().map(|c| &c.worn)
    }
}

pub fn bow_model(drawn: f32) -> &'static str {
    let drawn = drawn.floor();
    if drawn >= BOW_PULL_LARGE {
        "bow_pulling_2"
    } else if drawn > BOW_PULL_SMALL {
        "bow_pulling_1"
    } else if drawn > 0.0 {
        "bow_pulling_0"
    } else {
        "bow"
    }
}

pub fn hand_use(worn: Option<&Worn>, ticks: Option<UseTicks>, partial: f32) -> HandUse {
    let (Some(worn), Some(ticks)) = (worn, ticks) else {
        return HandUse::None;
    };
    if is_sword(worn.item) {
        HandUse::Block
    } else if worn.item == ITEM_BOW {
        HandUse::Bow {
            drawn: (ticks.max - ticks.remaining) as f32 + partial,
        }
    } else if ticks.max < CONTINUOUS_USE_LIMIT {
        HandUse::Eat {
            remaining: ticks.remaining as f32 - partial + 1.0,
            total: ticks.max as f32,
        }
    } else {
        HandUse::None
    }
}

pub fn hand_style(old: OldAnimations, held: Option<&Worn>) -> HandStyle {
    HandStyle {
        block_swing: old.block_hit,
        old_block: old.block_pose,
        old_bow: old.bow_pose,
        old_rod: old.first_person_items && held.is_some_and(|worn| worn.item == ITEM_FISHING_ROD),
        old_eat: old.eating,
        use_swing: old.use_swing,
    }
}

pub fn pose(
    state: &HandState,
    swing: f32,
    bobbing: Bobbing,
    ticks: Option<UseTicks>,
    old: OldAnimations,
    partial: f32,
) -> HandPose {
    HandPose {
        left: false,
        style: hand_style(old, state.shown()),
        lowered: state.drawn_lowered(partial),
        swing,
        bobbing,
        using: hand_use(state.shown(), ticks, partial),
        sway: state.sway(partial),
        pitch: state.pitch(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carried(slot: u8, item: u16) -> Option<Carried> {
        Some(Carried {
            slot,
            worn: Worn::plain(item),
        })
    }

    fn run(state: &mut HandState, ticks: u32, carried: Option<Carried>) {
        for _ in 0..ticks {
            state.tick(carried.clone());
        }
    }

    #[test]
    fn options_map_to_the_hand_style_and_the_rod_needs_a_rod() {
        let rod = Worn::plain(ITEM_FISHING_ROD);
        let sword = Worn::plain(276);
        assert_eq!(
            hand_style(OldAnimations::default(), Some(&rod)),
            HandStyle::default()
        );
        let all = OldAnimations {
            block_hit: true,
            block_pose: true,
            bow_pose: true,
            first_person_items: true,
            third_person_item: true,
            armour_tint: true,
            eating: true,
            use_swing: true,
        };
        let style = hand_style(all, Some(&rod));
        assert!(style.block_swing && style.old_block && style.old_bow && style.old_eat);
        assert!(style.use_swing);
        assert!(style.old_rod);
        assert!(!hand_style(all, Some(&sword)).old_rod);
        assert!(!hand_style(all, None).old_rod);
        let eating_only = hand_style(
            OldAnimations {
                eating: true,
                ..OldAnimations::default()
            },
            Some(&rod),
        );
        assert!(eating_only.old_eat && !eating_only.old_block && !eating_only.old_rod);
        let bow_only = hand_style(
            OldAnimations {
                bow_pose: true,
                ..OldAnimations::default()
            },
            Some(&sword),
        );
        assert!(bow_only.old_bow && !bow_only.old_block && !bow_only.block_swing);
        let block_only = hand_style(
            OldAnimations {
                block_pose: true,
                ..OldAnimations::default()
            },
            Some(&rod),
        );
        assert!(block_only.old_block && !block_only.old_bow && !block_only.old_rod);
    }

    #[test]
    fn a_new_hand_raises_the_item_in_three_ticks() {
        let mut state = HandState::default();
        state.tick(carried(0, 276));
        assert_eq!(state.shown().map(|w| w.item), Some(276));
        run(&mut state, 3, carried(0, 276));
        assert!((state.current - 1.0).abs() < 1e-5, "{}", state.current);
        run(&mut state, 1, carried(0, 276));
        assert!(state.lowered(0.0).abs() < 1e-5, "{}", state.lowered(0.0));
    }

    #[test]
    fn changing_the_item_lowers_it_before_the_new_one_shows() {
        let mut state = HandState::default();
        run(&mut state, 10, carried(0, 276));
        assert!(state.lowered(0.0).abs() < 1e-5);
        state.tick(carried(1, 261));
        assert_eq!(state.shown().map(|w| w.item), Some(276));
        assert!((state.current - 0.6).abs() < 1e-5);
        state.tick(carried(1, 261));
        assert!((state.current - 0.2).abs() < 1e-5);
        assert_eq!(state.shown().map(|w| w.item), Some(276));
        state.tick(carried(1, 261));
        assert_eq!(state.shown().map(|w| w.item), Some(261));
        run(&mut state, 5, carried(1, 261));
        assert!(state.lowered(0.0).abs() < 1e-5);
    }

    #[test]
    fn the_equip_animation_interpolates_between_ticks() {
        let mut state = HandState::default();
        run(&mut state, 1, carried(0, 276));
        run(&mut state, 1, carried(0, 276));
        let lowered = state.lowered(0.5);
        assert!((lowered - 0.8).abs() < 1e-5, "{lowered}");
    }

    #[test]
    fn an_empty_hand_stays_raised_and_damage_alone_does_not_re_equip() {
        let mut state = HandState::default();
        run(&mut state, 5, None);
        assert!(state.lowered(0.0).abs() < 1e-5);
        assert!(state.shown().is_none());
        let mut worn = carried(0, 276);
        run(&mut state, 6, worn.clone());
        worn.as_mut().unwrap().worn.damage = 40;
        state.tick(worn);
        assert!((state.current - 1.0).abs() < 1e-5);
        let mut block = carried(0, 35);
        run(&mut state, 6, block.clone());
        block.as_mut().unwrap().worn.damage = 3;
        state.tick(block);
        assert!(state.current < 1.0);
    }

    #[test]
    fn replacing_a_head_in_the_same_slot_updates_the_displayed_owner() {
        let head = |name: &str| {
            let mut worn = Worn::plain(mako_world::item_data::ITEM_SKULL);
            worn.damage = i16::from(mako_world::item_data::PLAYER_SKULL);
            worn.skull_owner = Some(std::sync::Arc::new(mako_world::SkullOwner::Name(
                name.into(),
            )));
            Some(Carried { slot: 0, worn })
        };
        let mut state = HandState::default();
        run(&mut state, 6, head("first"));
        run(&mut state, 6, head("second"));
        assert_eq!(
            state.shown().and_then(|worn| worn.skull_owner.as_deref()),
            Some(&mako_world::SkullOwner::Name("second".into()))
        );
    }

    #[test]
    fn enchanting_the_held_item_dips_the_hand_and_shows_the_glint() {
        let mut state = HandState::default();
        let mut sword = carried(0, 276);
        run(&mut state, 6, sword.clone());
        sword.as_mut().unwrap().worn.enchanted = true;
        state.tick(sword.clone());
        assert!((state.current - 0.6).abs() < 1e-5);
        assert!(state.shown().is_some_and(|worn| !worn.enchanted));
        run(&mut state, 6, sword);
        assert!(state.shown().is_some_and(|worn| worn.enchanted));
        assert!(state.lowered(0.0).abs() < 1e-5);
    }

    #[test]
    fn use_poses_follow_the_item_kind() {
        let sword = Worn::plain(276);
        let bow = Worn::plain(ITEM_BOW);
        let apple = Worn::plain(260);
        let long = Some(UseTicks {
            remaining: 71_990,
            max: 72_000,
        });
        let short = Some(UseTicks {
            remaining: 20,
            max: 32,
        });
        assert_eq!(hand_use(Some(&sword), long, 0.0), HandUse::Block);
        assert_eq!(
            hand_use(Some(&bow), long, 0.5),
            HandUse::Bow { drawn: 10.5 }
        );
        assert_eq!(
            hand_use(Some(&apple), short, 0.25),
            HandUse::Eat {
                remaining: 20.75,
                total: 32.0
            }
        );
        assert_eq!(hand_use(Some(&apple), long, 0.0), HandUse::None);
        assert_eq!(hand_use(Some(&sword), None, 0.0), HandUse::None);
        assert_eq!(hand_use(None, short, 0.0), HandUse::None);
    }

    #[test]
    fn the_arm_lags_behind_a_turn_and_catches_up() {
        let mut state = HandState::default();
        state.set_look(10.0, 0.0);
        run(&mut state, 3, None);
        assert_eq!(state.sway(0.0), [0.0, 0.0]);
        state.set_look(50.0, 20.0);
        state.tick(None);
        let [pitch, yaw] = state.sway(0.0);
        assert!((yaw - 40.0).abs() < 1e-3, "{yaw}");
        assert!((pitch - 20.0).abs() < 1e-3, "{pitch}");
        let [pitch_half, yaw_half] = state.sway(0.5);
        assert!((yaw_half - 30.0).abs() < 1e-3, "{yaw_half}");
        assert!((pitch_half - 15.0).abs() < 1e-3, "{pitch_half}");
        run(&mut state, 20, None);
        let [pitch, yaw] = state.sway(0.0);
        assert!(pitch.abs() < 1e-3 && yaw.abs() < 1e-3);
    }

    #[test]
    fn the_arm_takes_the_short_way_over_the_yaw_wrap() {
        let mut state = HandState::default();
        state.set_look(179.0, 0.0);
        run(&mut state, 2, None);
        state.set_look(-179.0, 0.0);
        state.tick(None);
        let [_, yaw] = state.sway(0.0);
        assert!((yaw - 2.0).abs() < 1e-3, "{yaw}");
    }

    #[test]
    fn the_bow_sprite_follows_the_draw_time() {
        assert_eq!(bow_model(0.0), "bow");
        assert_eq!(bow_model(0.9), "bow");
        assert_eq!(bow_model(3.0), "bow_pulling_0");
        assert_eq!(bow_model(13.9), "bow_pulling_0");
        assert_eq!(bow_model(14.0), "bow_pulling_1");
        assert_eq!(bow_model(18.0), "bow_pulling_2");
    }

    #[test]
    fn smooth_swap_eases_scales_the_dip_and_speeds_it_up() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!((ease(0.5) - 0.5).abs() < 1e-6);
        // Slow at both ends: a tenth of the way in time is under a tenth of the way in distance.
        assert!(ease(0.1) < 0.1 && ease(0.9) > 0.9);

        let mut vanilla = HandState::default();
        run(&mut vanilla, 10, carried(0, 276));
        vanilla.tick(carried(1, 261));
        assert!((vanilla.drawn_lowered(1.0) - 0.4).abs() < 1e-5);

        let mut smooth = HandState::default();
        smooth.set_swap(Some(SwapStyle {
            speed: 1.5,
            depth: 0.5,
        }));
        run(&mut smooth, 10, carried(0, 276));
        smooth.tick(carried(1, 261));
        // 1.5 times the vanilla step: 0.6 lowered after one tick, drawn as ease(0.6) * 0.5.
        assert!((smooth.lowered(1.0) - 0.6).abs() < 1e-5);
        assert!((smooth.drawn_lowered(1.0) - ease(0.6) * 0.5).abs() < 1e-5);
        // Faster: the new item shows after two ticks instead of three.
        smooth.tick(carried(1, 261));
        assert_eq!(smooth.shown().map(|w| w.item), Some(261));
        // Never lower than the depth.
        run(&mut smooth, 10, carried(1, 261));
        assert!(smooth.drawn_lowered(0.5) <= 0.5);
        smooth.reset();
        assert_eq!(smooth.swap.map(|s| s.depth), Some(0.5));
    }
}
