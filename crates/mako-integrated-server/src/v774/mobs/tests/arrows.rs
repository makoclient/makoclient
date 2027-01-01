use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::SpawnEntity;

use super::*;

#[test]
fn a_skeleton_shoots_arrows_that_hurt() {
    let mut fx = Fixture::new();
    let ground = fx.surface();
    let mut mobs = quiet();
    mobs.spawn(MobKind::Skeleton, [0.5, ground, 0.5], 0.0);
    let players = [player([0.5, ground, 7.5])];
    let mut out = MobOutput::default();
    for _ in 0..200 {
        fx.tick(&mut mobs, &players, 18_000, &mut out);
    }
    let arrows: Vec<_> = out
        .broadcast
        .iter()
        .filter(|p| mako_protocol::packet::packet_id(p).ok() == Some(SpawnEntity::ID))
        .filter_map(|p| SpawnEntity::decode(p).ok())
        .filter(|s| s.kind == EntityIds::default().arrow)
        .collect();
    assert!(!arrows.is_empty(), "arrows were shot");
    assert!(
        out.hits
            .iter()
            .any(|h| h.damage_type == DAMAGE_MOB_PROJECTILE && h.amount >= 3.0),
        "at least one arrow hit: {:?}",
        out.hits
    );
}
