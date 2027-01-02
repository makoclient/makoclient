//! What players hear of each other: who is in the world, who comes and goes, and what everybody
//! looks like. A real host tells it the same way (Oracle traces run 52754128808).

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    EntityEvent, PlayerInfoEntry, PlayerInfoUpdate, RemoveEntities, SpawnEntity,
};
use mako_protocol::v774::login::ProfileProperty;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound::SystemChat;
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::SetEquipment;

use super::{Peer, State, angle_byte};
use crate::v774::commands::{string, tr};
use crate::v774::session::{Output, Phase, Session, SessionError};

/// All eight fields of an entry: that is how a player gets into the list.
const WHOLE_ENTRY: u8 = 0xff;
/// The one field about the hat and the one about the time a player's answers take.
const HAT: u8 = 0x80;
const LATENCY: u8 = 0x10;
const KEEP_ALIVE_TICKS: u64 = 300;
/// How often everybody hears the times of all.
const PING_TICKS: u64 = 601;
/// A dead player lies there for this long, then there is a puff and nothing left.
const LIES_FOR: u32 = 20;
const EVENT_PUFF: i8 = 60;
/// Who holds what in which hand changes places.
const EVENT_HANDS_SWAPPED: i8 = 55;
/// Held items and armour that take more than this are shown without what makes them special, so
/// that nobody can flood the others with them.
const MAX_EQUIPMENT_BYTES: usize = 64 * 1024;

fn entry(session: &Session) -> PlayerInfoEntry {
    PlayerInfoEntry {
        uuid: session.uuid(),
        name: Some(session.name().to_owned()),
        properties: session.properties().to_vec(),
        chat_session: None,
        game_mode: Some(session.mode().id().into()),
        listed: Some(true),
        latency: Some(session.latency()),
        display_name: None,
        list_order: Some(0),
        show_hat: Some(session.looks().hat()),
    }
}

fn info(actions: u8, entries: Vec<PlayerInfoEntry>) -> Option<Vec<u8>> {
    (PlayerInfoUpdate { actions, entries }).encode().ok()
}

/// What changed about what a player holds and wears since `told`, which is brought up to date.
fn equipment(session: &Session, told: &mut [Slot; 6]) -> Vec<Vec<u8>> {
    let now = session.equipment();
    let entity_id = session.entity_id();
    let mut payloads = Vec::new();
    if told[0] != told[1] && told[0] == *now[1] && told[1] == *now[0] {
        told.swap(0, 1);
        let status = EVENT_HANDS_SWAPPED;
        payloads.extend((EntityEvent { entity_id, status }).encode().ok());
    }
    let mut slots: Vec<(u8, Slot)> = Vec::new();
    for (slot, (told, now)) in (0..).zip(told.iter_mut().zip(now)) {
        if told != now {
            told.clone_from(now);
            slots.push((slot, now.clone()));
        }
    }
    if slots.is_empty() {
        return payloads;
    }
    let packet = |slots| (SetEquipment { entity_id, slots }).encode().ok();
    let plain: Vec<_> = slots
        .iter()
        .map(|(slot, stack)| {
            let mut plain = Slot::empty();
            (plain.item_id, plain.count) = (stack.item_id, stack.count);
            (*slot, plain)
        })
        .collect();
    let shown = packet(slots).filter(|payload| payload.len() <= MAX_EQUIPMENT_BYTES);
    payloads.extend(shown.or_else(|| packet(plain)));
    payloads
}

impl Peer {
    /// Dead for so long that the others see nothing of the player any more.
    pub(super) fn gone(&self) -> bool {
        self.lain >= LIES_FOR
    }

    /// The packets that put this player into the world of another, where the moves that follow
    /// start.
    fn spawn(&self, kind: i32) -> impl Iterator<Item = Vec<u8>> {
        let session = &self.session;
        let entity = SpawnEntity {
            entity_id: session.entity_id(),
            uuid: session.uuid(),
            kind,
            position: self.last_pos,
            velocity: LpVec3([0.0; 3]),
            pitch: self.last_pitch,
            yaw: self.last_yaw,
            head_yaw: self.last_yaw,
            data: 0,
        };
        let body = session.whole_body().encode().ok();
        let attributes = session.whole_attributes().encode().ok();
        entity
            .encode()
            .ok()
            .into_iter()
            .chain(body)
            .chain(attributes)
    }

    /// Puts the player where it is now into the world of the others, who know nothing of what it
    /// wears yet.
    fn appear(&mut self, kind: i32) -> impl Iterator<Item = Vec<u8>> {
        self.last_pos = self.session.position();
        self.last_yaw = angle_byte(self.session.yaw());
        self.last_pitch = angle_byte(self.session.pitch());
        self.told_equipment = Default::default();
        self.session.body_told();
        self.spawn(kind)
    }

    /// Death, a new life, the body and the equipment, in this order.
    fn tell(&mut self, kind: i32, out: &mut Output) -> Result<(), SessionError> {
        let entity_id = self.session.entity_id();
        let removed = RemoveEntities {
            entity_ids: vec![entity_id],
        };
        if self.session.vitals().dead {
            if !self.gone() {
                self.lain += 1;
                if self.gone() {
                    let status = EVENT_PUFF;
                    out.send_all(&EntityEvent { entity_id, status })?;
                    out.send_others(&removed)?;
                }
            }
        } else if self.lain > 0 {
            if !self.gone() {
                out.send_others(&removed)?;
            }
            self.lain = 0;
            out.send(&self.session.whole_body())?;
            let whole = self.appear(kind);
            out.others.extend(whole);
            // The real server tells those who see the player come back everything twice.
            out.send_others(&self.session.whole_attributes())?;
        }
        let before = self.session.looks_told();
        if self.session.looks().hat() != before.hat() {
            out.broadcast.extend(info(HAT, vec![entry(&self.session)]));
        }
        self.session.tell_body(out)?;
        if !self.gone() {
            let equipment = equipment(&self.session, &mut self.told_equipment);
            out.others.extend(equipment);
        }
        Ok(())
    }
}

/// The yellow line about somebody who comes or goes.
pub(super) fn line(key: &str, session: &Session) -> Option<Vec<u8>> {
    let mut content = tr(key, vec![session.chat_name()]);
    if let Nbt::Compound(parts) = &mut content {
        parts.push(("color".to_owned(), string("yellow")));
    }
    let action_bar = false;
    (SystemChat {
        content,
        action_bar,
    })
    .encode()
    .ok()
}

impl State {
    pub(super) fn announce_join(&mut self, id: u64) {
        let player = self.config.entity_ids().player;
        let Some(joiner) = self.peers.get_mut(&id) else {
            return;
        };
        let mut about: Vec<Vec<u8>> = Vec::new();
        about.extend(line("multiplayer.player.joined", &joiner.session));
        about.extend(info(WHOLE_ENTRY, vec![entry(&joiner.session)]));
        about.extend(joiner.appear(player));
        joiner.announced = true;
        self.broadcast_except(id, &about);

        let others = || {
            let others = self.peers.iter().filter(|(other, _)| **other != id);
            let others = others.map(|(_, peer)| peer);
            others.filter(|peer| peer.session.phase() == Phase::Play)
        };
        let mut own: Vec<Vec<u8>> = Vec::new();
        let entries = others().map(|other| entry(&other.session)).collect();
        own.extend(info(WHOLE_ENTRY, entries));
        let joiner = self.peers.get(&id);
        own.extend(joiner.and_then(|peer| info(WHOLE_ENTRY, vec![entry(&peer.session)])));
        for other in others().filter(|other| !other.gone()) {
            own.extend(other.spawn(player));
            own.extend(equipment(&other.session, &mut Default::default()));
        }
        own.extend(self.items.announce());
        own.extend(self.mobs.announce());
        if let Some(joiner) = joiner {
            for payload in own {
                let _ = joiner.tx.send(payload);
            }
        }
    }

    /// Tells what changed about everybody's body since the last tick, and lets the body follow.
    pub(super) fn tell_bodies(&mut self) {
        let player = self.config.entity_ids().player;
        let mut said = Vec::new();
        for (id, peer) in &mut self.peers {
            if !peer.announced || peer.session.phase() != Phase::Play {
                continue;
            }
            let mut out = Output::default();
            if let Err(error) = peer.tell(player, &mut out) {
                log::warn!("cannot tell how a player looks: {error}");
            }
            for payload in std::mem::take(&mut out.own) {
                let _ = peer.tx.send(payload);
            }
            peer.session.tick_body(&mut self.world, &self.physics);
            if !out.broadcast.is_empty() || !out.others.is_empty() {
                said.push((*id, out));
            }
        }
        for (id, out) in said {
            self.broadcast(&out.broadcast);
            self.broadcast_except(id, &out.others);
        }
    }

    /// Asks everybody for a sign of life, and tells everybody how long the answers take.
    pub(super) fn tell_pings(&mut self) {
        self.beats += 1;
        if self.beats.is_multiple_of(KEEP_ALIVE_TICKS) {
            let id = self.beats as i64;
            for peer in self.peers.values_mut() {
                let mut out = Output::default();
                if peer.session.phase() != Phase::Play
                    || peer.session.ask_alive(id, &mut out).is_err()
                {
                    continue;
                }
                for payload in out.own {
                    let _ = peer.tx.send(payload);
                }
            }
        }
        if self.beats.is_multiple_of(PING_TICKS) {
            let playing = self.peers.values().map(|peer| &peer.session);
            let playing = playing.filter(|session| session.phase() == Phase::Play);
            let pings = info(LATENCY, playing.map(entry).collect());
            self.broadcast(pings.as_slice());
        }
    }

    pub(super) fn dress_owner(&mut self, skin: Vec<ProfileProperty>) {
        let owner = self.peers.values_mut().find(|peer| peer.queue.is_none());
        if let Some(owner) = owner {
            owner.session.set_skin(skin);
        }
    }
}

#[cfg(test)]
mod attribute_tests;
#[cfg(test)]
mod wear_tests;
