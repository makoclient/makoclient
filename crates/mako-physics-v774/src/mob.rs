/// Width and height in blocks of the entities the integrated server spawns,
/// by registry name, from the Minecraft Wiki.
pub fn entity_dimensions(name: &str) -> Option<(f32, f32)> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    Some(match short {
        "player" => (0.6, 1.8),
        "cow" => (0.9, 1.4),
        "pig" => (0.9, 0.9),
        "sheep" => (0.9, 1.3),
        "chicken" => (0.4, 0.7),
        "zombie" => (0.6, 1.95),
        "skeleton" => (0.6, 1.99),
        "creeper" => (0.6, 1.7),
        "spider" => (1.4, 0.9),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_mobs_have_their_wiki_sizes() {
        assert_eq!(entity_dimensions("minecraft:cow"), Some((0.9, 1.4)));
        assert_eq!(entity_dimensions("chicken"), Some((0.4, 0.7)));
        assert_eq!(entity_dimensions("minecraft:warden"), None);
    }
}
