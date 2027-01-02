use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::{MoveEntityPos, SpawnEntity};
use mako_protocol::v774::metadata::clientbound::SetEntityData;

use super::*;

#[test]
fn a_spawned_mob_sends_its_entity_and_only_its_health() {
    let mut mobs = quiet();
    let (id, payloads) = mobs.spawn(MobKind::Pig, [0.5, 70.0, 0.5], 90.0);
    assert_eq!(
        ids(&payloads),
        vec![SpawnEntity::ID, SetEntityData::ID],
        "an entity and its non-default data, as in the real traces"
    );
    // The real server's data packet for a mob with AI: its health only (here 10.0), the
    // float serializer id 3 at index 9.
    let mut want = Vec::new();
    mako_protocol::codec::write_var_int(&mut want, SetEntityData::ID);
    mako_protocol::codec::write_var_int(&mut want, id);
    want.extend([0x09, 0x03, 0x41, 0x20, 0x00, 0x00, 0xff]);
    assert_eq!(payloads[1], want);
    let spawn = SpawnEntity::decode(&payloads[0]).unwrap();
    assert_eq!(spawn.kind, EntityIds::default().mob(MobKind::Pig));
    assert_eq!(spawn.position, [0.5, 70.0, 0.5]);
    assert_eq!(spawn.yaw, angle_byte(90.0));
    assert_eq!(spawn.head_yaw, angle_byte(90.0));
}

/// A mob is told every few ticks, and somebody can join in between.
#[test]
fn who_joins_sees_a_walking_mob_where_the_others_see_it() {
    let mut mobs = quiet();
    mobs.spawn(MobKind::Cow, [0.5, 64.0, 0.5], 0.0);
    mobs.list[0].position[0] += 0.5;
    let shown = mobs.announce();
    let shown = shown.iter().find_map(|p| SpawnEntity::decode(p).ok());
    let told = mobs.list[0].sync_payloads();
    let moved = told.iter().find_map(|p| MoveEntityPos::decode(p).ok());
    let steps = f64::from(moved.unwrap().dx) / 4096.0;
    assert_eq!(shown.unwrap().position[0] + steps, 1.0);
}
