//! From which distance on an entity is no longer drawn. The real client was asked for every type
//! at seven pairs of Render Distance and Entity Distance (`EntityRangeProbe`, run 52131342865, and
//! 53176649695 for another player): 64 blocks times the mean edge of the hitbox, times the two
//! options, with the exceptions below.

const BLOCKS_PER_EDGE: f64 = 64.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawRange(f64);

impl Default for DrawRange {
    fn default() -> Self {
        Self(1.0)
    }
}

impl DrawRange {
    /// The Entity Distance option, times an eighth of the render distance between 1 and 2.5.
    pub fn new(render_distance: u32, entity_distance: f32) -> Self {
        let chunks = (f64::from(render_distance) / 8.0).clamp(1.0, 2.5);
        Self(chunks * f64::from(entity_distance))
    }

    pub fn factor(self) -> f64 {
        self.0
    }

    /// The range of an entity type with a hitbox of this mean edge length.
    pub fn of(self, name: &str, mean_edge: f64) -> f64 {
        let mean_edge = if mean_edge > 0.0 { mean_edge } else { 1.0 };
        let plain = mean_edge * BLOCKS_PER_EDGE;
        match name.strip_prefix("minecraft:").unwrap_or(name) {
            "phantom" => f64::INFINITY,
            "marker" => 0.0,
            "item_frame" | "glow_item_frame" => 1024.0 * self.0,
            "arrow" | "spectral_arrow" | "trident" | "player" => plain * 10.0 * self.0,
            "leash_knot" => 32.0,
            "shulker_bullet" => 128.0,
            "armor_stand" | "breeze_wind_charge" | "dragon_fireball" | "egg" | "ender_pearl"
            | "experience_bottle" | "eye_of_ender" | "fireball" | "firework_rocket"
            | "fishing_bobber" | "lingering_potion" | "small_fireball" | "snowball"
            | "splash_potion" | "wind_charge" | "wither_skull" => plain * 4.0,
            _ => plain * self.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_options_scale_most_ranges_but_not_thrown_things() {
        let near = DrawRange::new(4, 1.0);
        assert_eq!(near, DrawRange::new(8, 1.0));
        assert_eq!(near.of("minecraft:item", 0.25), 16.0);
        assert_eq!(near.of("minecraft:lightning_bolt", 0.0), 64.0);
        assert_eq!(DrawRange::new(8, 0.5).of("minecraft:player", 1.0), 320.0);
        assert_eq!(DrawRange::new(8, 0.5).of("minecraft:mannequin", 1.0), 32.0);
        let far = DrawRange::new(32, 2.0);
        assert_eq!(far.of("minecraft:item", 0.25), 80.0);
        assert_eq!(far.of("minecraft:snowball", 0.25), 64.0);
        assert!(far.of("minecraft:phantom", 0.7).is_infinite());
    }
}
