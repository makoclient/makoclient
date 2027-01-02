//! The sounds of mobs and the packets that play them.

use mako_protocol::packet::Packet;
use mako_protocol::v774::hud::clientbound::Sound;
use mako_protocol::v774::hud::{CustomSound, SoundHolder};

use super::{Mob, MobKind, MobOutput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SoundEvent {
    Ambient,
    Hurt,
    Death,
    Step,
}

/// Sound sources of the sound packet.
pub(super) const SOURCE_HOSTILE: i32 = 5;
pub(super) const SOURCE_NEUTRAL: i32 = 6;
/// Blocks a mob walks between two footsteps (the real zombie and cow: 1.65).
pub(super) const STRIDE: f64 = 1.65;
const STEP_VOLUME: f32 = 0.15;
/// Ticks of quiet an ambient sound leaves (the real mobs sounded about every 120 ticks).
pub(super) const AMBIENT_QUIET: i32 = -80;

/// A sound packet at `at`.
pub(in crate::v774) fn sound_payload(
    id: i32,
    source: i32,
    at: [f64; 3],
    volume: f32,
    pitch: f32,
    seed: i64,
) -> Option<Vec<u8>> {
    holder_payload(SoundHolder::Registry(id), source, at, volume, pitch, seed)
}

pub(in crate::v774) fn named_sound_payload(
    name: &str,
    source: i32,
    at: [f64; 3],
    volume: f32,
    pitch: f32,
    seed: i64,
) -> Option<Vec<u8>> {
    let sound = SoundHolder::Direct(CustomSound {
        name: format!("minecraft:{name}"),
        fixed_range: None,
    });
    holder_payload(sound, source, at, volume, pitch, seed)
}

fn holder_payload(
    sound: SoundHolder,
    source: i32,
    at: [f64; 3],
    volume: f32,
    pitch: f32,
    seed: i64,
) -> Option<Vec<u8>> {
    (Sound {
        sound,
        source,
        x: (at[0] * 8.0) as i32,
        y: (at[1] * 8.0) as i32,
        z: (at[2] * 8.0) as i32,
        volume,
        pitch,
        seed,
    })
    .encode()
    .ok()
}

impl Mob {
    /// Plays one of this mob's sounds where it stands.
    pub(super) fn play(&mut self, event: SoundEvent, out: &mut MobOutput) {
        let Some(id) = self.kind.sound(event) else {
            return;
        };
        let (source, base) = match (event, self.kind) {
            (SoundEvent::Step, _) => (SOURCE_HOSTILE, STEP_VOLUME),
            (_, MobKind::Cow) => (SOURCE_NEUTRAL, 0.4),
            _ => (SOURCE_NEUTRAL, 1.0),
        };
        let source = if event == SoundEvent::Step && !self.kind.hostile() {
            SOURCE_NEUTRAL
        } else if self.kind.hostile() {
            SOURCE_HOSTILE
        } else {
            source
        };
        let pitch = if event == SoundEvent::Step {
            1.0
        } else {
            let base = if self.farm.is_baby() { 1.5 } else { 1.0 };
            base + (self.rng.unit() - self.rng.unit()) as f32 * 0.2
        };
        let seed = (self.rng.unit() * 9.0e15) as i64;
        out.broadcast
            .extend(sound_payload(id, source, self.position, base, pitch, seed));
    }
}
