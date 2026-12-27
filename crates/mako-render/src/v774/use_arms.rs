//! The arms of a player who uses an item, seen from outside: a raised shield, a drawn bow, a crossbow
//! being loaded or held ready, a trident before the throw, a goat horn and a brush. Read off the
//! real client's own model (`1.21.11-model-use`, oracle run 52152132563), which these reach within
//! 0.001 radians before the sway of the arms is added.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_6, PI};

/// What an arm is busy with.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ArmUse {
    #[default]
    None,
    Block,
    Bow,
    Trident,
    /// A crossbow being loaded, 0 to 1. It takes both arms, as the bow and the loaded crossbow do.
    Load(f32),
    Loaded,
    Horn,
    Brush,
}

impl ArmUse {
    fn takes_both(self) -> bool {
        matches!(self, Self::Bow | Self::Load(_) | Self::Loaded)
    }
}

const SHIELD_OUT: f32 = FRAC_PI_6;
/// A raised shield follows the look down only this far.
const SHIELD_DOWN: f32 = 25.0 * PI / 180.0;
const HORN_UP: f32 = 85.0 * PI / 180.0;

/// The pitch and yaw of an arm, `None` when it only holds or hangs. `uses` are those of the right
/// and the left arm, `side` is 0 for the right one; `walk` is the swing of the step and `look` the
/// pitch and yaw of the head, all in radians.
pub(super) fn used_arm(
    uses: [ArmUse; 2],
    side: usize,
    walk: f32,
    look: [f32; 2],
) -> Option<[f32; 2]> {
    let [pitch, yaw] = look;
    let out = if side == 0 { -1.0 } else { 1.0 };
    let other = uses[1 - side];
    // The arm that helps with a bow or a crossbow.
    if other.takes_both() && !uses[side].takes_both() {
        return Some(match other {
            ArmUse::Load(share) => [-FRAC_PI_2 + 0.6 * (1.0 - share), out * (0.4 + 0.45 * share)],
            ArmUse::Loaded => [-1.5 + pitch, out * 0.6 + yaw],
            _ => [-FRAC_PI_2 + pitch, out * 0.5 + yaw],
        });
    }
    Some(match uses[side] {
        ArmUse::None => return None,
        ArmUse::Block => [
            walk * 0.5 - 0.3 * PI + pitch.min(SHIELD_DOWN),
            out * SHIELD_OUT + yaw.clamp(-SHIELD_OUT, SHIELD_OUT),
        ],
        ArmUse::Bow => [-FRAC_PI_2 + pitch, out * 0.1 + yaw],
        ArmUse::Trident => [walk * 0.5 - PI, 0.0],
        ArmUse::Load(_) => [-FRAC_PI_2 + 0.6, out * 0.8],
        ArmUse::Loaded => [-FRAC_PI_2 + 0.1 + pitch, out * 0.3 + yaw],
        ArmUse::Horn => [pitch - HORN_UP, out * FRAC_PI_6 + yaw],
        ArmUse::Brush => [walk * 0.5 - PI / 5.0, 0.0],
    })
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// Both arms of every recorded frame, with the sway that all arms have taken off.
    #[test]
    fn used_arms_match_the_recorded_ones() {
        let traces = [
            include_str!("../../../mako-difftest/traces/1.21.11-model-use/shield_off.json"),
            include_str!("../../../mako-difftest/traces/1.21.11-model-use/bow.json"),
            include_str!("../../../mako-difftest/traces/1.21.11-model-use/crossbow.json"),
            include_str!("../../../mako-difftest/traces/1.21.11-model-use/crossbow_off.json"),
            include_str!("../../../mako-difftest/traces/1.21.11-model-use/trident.json"),
            include_str!("../../../mako-difftest/traces/1.21.11-model-use/horn.json"),
            include_str!("../../../mako-difftest/traces/1.21.11-model-use/brush.json"),
        ];
        let mut seen = std::collections::BTreeMap::<String, u32>::new();
        for trace in traces {
            let trace: Value = serde_json::from_str(trace).unwrap();
            let ticks = trace["ticks"].as_array().unwrap().iter();
            for frame in ticks.flat_map(|tick| tick["models"].as_array().into_iter().flatten()) {
                let state = &frame["state"];
                let number = |key: &str| state[key].as_f64().unwrap() as f32;
                let share = number("ticksUsingItem") / number("maxCrossbowChargeDuration");
                let uses =
                    ["rightArmPose", "leftArmPose"].map(|arm| match state[arm].as_str().unwrap() {
                        "BLOCK" => ArmUse::Block,
                        "BOW_AND_ARROW" => ArmUse::Bow,
                        "THROW_TRIDENT" => ArmUse::Trident,
                        "CROSSBOW_CHARGE" => ArmUse::Load(share.min(1.0)),
                        "CROSSBOW_HOLD" => ArmUse::Loaded,
                        "TOOT_HORN" => ArmUse::Horn,
                        "BRUSH" => ArmUse::Brush,
                        _ => ArmUse::None,
                    });
                let look = [number("xRot"), number("yRot")].map(f32::to_radians);
                let bob = (number("ageInTicks") * 0.067).sin() * 0.05;
                let stride = number("walkAnimationPos") * 0.6662;
                for (side, name) in ["right_arm", "left_arm"].into_iter().enumerate() {
                    let phase = if side == 0 { PI } else { 0.0 };
                    let walk = (stride + phase).cos() * number("walkAnimationSpeed");
                    let Some([pitch, yaw]) = used_arm(uses, side, walk, look) else {
                        continue;
                    };
                    let real = |axis: usize| frame["parts"][name][axis].as_f64().unwrap() as f32;
                    let mirror = if side == 0 { 1.0 } else { -1.0 };
                    let off = [real(3) - mirror * bob - pitch, real(4) - yaw];
                    assert!(
                        off.iter().all(|off| off.abs() < 2e-3),
                        "{name} {uses:?} at {}: {off:?}",
                        number("ageInTicks")
                    );
                    let kind = format!("{:?}", uses[side]);
                    let kind = kind.split('(').next().unwrap();
                    *seen.entry(format!("{name} {kind}")).or_default() += 1;
                }
            }
        }
        assert!(
            seen.len() >= 11 && seen.values().all(|&n| n > 10),
            "{seen:?}"
        );
    }
}
