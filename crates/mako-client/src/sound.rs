use std::sync::Arc;

use glam::Vec3;
use mako_assets::{MinecraftDir, ResourcePack};
use mako_audio::{Audio, Listener, MusicContext, Volumes};
use mako_physics::{
    ClickSound, Cue, Player, TickEnd, TickStart, Walker, break_cue, hit_cue, place_cue,
};
use mako_world::World;

use crate::mods::KillSound;
use crate::net::NetSound;
use crate::world_sounds;

const ASSET_INDEX: &str = "1.8";
const UI_CLICK_VOLUME: f32 = 0.25;
const HIT_DING_VOLUME: f32 = 0.18;
const HIT_DING_PITCH: f32 = 0.45;
const GLOBAL_EFFECT_DISTANCE: f64 = 2.0;

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn spread(&mut self, width: f32) -> f32 {
        (self.next_f32() - self.next_f32()) * width
    }
}

fn centre(at: [i32; 3]) -> [f64; 3] {
    at.map(|v| f64::from(v) + 0.5)
}

pub struct Sounds {
    audio: Audio,
    walker: Walker,
    rng: Rng,
    start: TickStart,
    cues: Vec<Cue>,
}

impl Sounds {
    pub fn new(volumes: Arc<Volumes>, enabled: bool, packs: Vec<ResourcePack>) -> Self {
        let audio = if enabled {
            match MinecraftDir::locate().and_then(|dir| dir.asset_store(ASSET_INDEX)) {
                Ok(store) => Audio::start(store.with_packs(packs), volumes),
                Err(error) => {
                    log::warn!("sound is off: {error}");
                    Audio::silent(volumes)
                }
            }
        } else {
            Audio::silent(volumes)
        };
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x2545_F491, |d| d.as_nanos() as u64);
        Self {
            audio,
            walker: Walker::default(),
            rng: Rng::new(seed),
            start: TickStart::default(),
            cues: Vec::new(),
        }
    }

    pub fn end_engine(&mut self) {
        self.audio = Audio::silent(self.audio.volumes().clone());
    }

    pub fn volumes(&self) -> &Arc<Volumes> {
        self.audio.volumes()
    }

    pub fn set_listener(&self, position: Vec3, mc_yaw_degrees: f32) {
        self.audio.set_listener(Listener {
            x: f64::from(position.x),
            y: f64::from(position.y),
            z: f64::from(position.z),
            yaw: mc_yaw_degrees,
        });
    }

    pub fn set_music(&self, context: Option<MusicContext>) {
        self.audio.set_music(context);
    }

    pub fn forget(&self) {
        self.audio.forget_sounds();
    }

    pub fn reset(&mut self) {
        self.walker.reset();
        self.stop_records();
    }

    pub fn stop_records(&self) {
        self.audio.stop_all_records();
    }

    pub fn local(&self, name: &str, volume: f32) {
        self.audio.play(name, None, volume, 1.0);
    }

    pub fn kill(&self, sound: &KillSound, volume: f32) {
        match sound {
            KillSound::Event(event) => self.local(event, volume),
            KillSound::File(file) => self.audio.play_file(file.clone(), volume),
        }
    }

    pub fn ui_click(&self) {
        self.audio
            .play("gui.button.press", None, UI_CLICK_VOLUME, 1.0);
    }

    pub fn named(&mut self, name: &str, at: [f64; 3], volume: f32, pitch: f32) {
        self.audio.play(name, Some(at), volume, pitch);
    }

    pub fn chest(&mut self, at: [f64; 3], opened: bool) {
        let pitch = world_sounds::chest_pitch(self.rng.next_f32());
        self.named(
            world_sounds::chest_event(opened),
            at,
            world_sounds::CHEST_VOLUME,
            pitch,
        );
    }

    pub fn roll(&mut self) -> f32 {
        self.rng.next_f32()
    }

    fn cue(&self, cue: Cue) {
        self.audio
            .play(cue.event, Some(cue.at), cue.volume, cue.pitch);
    }

    pub fn net(&mut self, sound: &NetSound, own: [f64; 3]) {
        match sound {
            NetSound::Named {
                name,
                at,
                volume,
                pitch,
            } => self.named(name, *at, *volume, *pitch),
            NetSound::BlockBroken { at, block } => {
                if let Some(cue) = break_cue(*at, *block) {
                    self.cue(cue);
                }
            }
            NetSound::OwnHurt => {
                let pitch = 1.0 + self.rng.spread(0.2);
                self.named("game.player.hurt", own, 1.0, pitch);
            }
            NetSound::GuardianCurse => self.audio.play("mob.guardian.curse", None, 1.0, 1.0),
            NetSound::ZombieRemedy { at } => {
                let volume = 1.0 + self.rng.next_f32();
                let pitch = 0.3 + self.rng.next_f32() * 0.7;
                self.named("mob.zombie.remedy", *at, volume, pitch);
            }
            NetSound::HitDing => self.audio.play(
                "random.successful_hit",
                None,
                HIT_DING_VOLUME,
                HIT_DING_PITCH,
            ),
            NetSound::Effect {
                id,
                at,
                data,
                global,
            } => self.effect(*id, *at, *data, *global, own),
        }
    }

    fn effect(&mut self, id: i32, at: [i32; 3], data: i32, global: bool, own: [f64; 3]) {
        if global {
            let Some(effect) = world_sounds::global_effect(id) else {
                return;
            };
            let target = centre(at);
            let delta = [target[0] - own[0], target[1] - own[1], target[2] - own[2]];
            let length = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
            let scale = if length > 0.0 {
                GLOBAL_EFFECT_DISTANCE / length
            } else {
                0.0
            };
            let at = [
                own[0] + delta[0] * scale,
                own[1] + delta[1] * scale,
                own[2] + delta[2] * scale,
            ];
            self.named(effect.event, at, effect.volume, 1.0);
            return;
        }
        if id == world_sounds::EFFECT_RECORD {
            match world_sounds::record_event(data) {
                Some(event) => self.audio.play_record(event, at),
                None => self.audio.stop_record(at),
            }
            return;
        }
        let Some(effect) = world_sounds::world_effect(id) else {
            return;
        };
        let rng = &mut self.rng;
        let pitch = effect.pitch.roll(&mut || rng.next_f32());
        self.named(effect.event, centre(at), effect.volume, pitch);
    }

    pub fn clicker(&mut self, sound: ClickSound, own: [f64; 3], online: bool) {
        match sound {
            ClickSound::DigHit { block, id } => {
                if let Some(cue) = hit_cue(block, id) {
                    self.cue(cue);
                }
            }
            ClickSound::Broke { block, id } => {
                if let Some(cue) = break_cue(block, id) {
                    self.cue(cue);
                }
            }
            ClickSound::Placed { block, id } => {
                if !online && let Some(cue) = place_cue(block, id) {
                    self.cue(cue);
                }
            }
            ClickSound::ToolBroke => {
                let pitch = 0.8 + self.rng.next_f32() * 0.4;
                self.named("random.break", own, 0.8, pitch);
            }
            ClickSound::Eat => {
                let volume = 0.5 + 0.5 * f32::from(self.rng.next_f32() >= 0.5);
                let pitch = 1.0 + self.rng.spread(0.2);
                self.named("random.eat", own, volume, pitch);
            }
            ClickSound::Drink => {
                let pitch = 0.9 + self.rng.next_f32() * 0.1;
                self.named("random.drink", own, 0.5, pitch);
            }
        }
    }

    pub fn begin_tick(&mut self, player: &Player) {
        self.start = TickStart::of(player);
    }

    pub fn end_tick(&mut self, player: &Player, world: &World) {
        let end = TickEnd::of(player, world);
        self.cues.clear();
        let rng = &mut self.rng;
        self.walker
            .tick(&self.start, &end, &mut || rng.next_f32(), &mut self.cues);
        for i in 0..self.cues.len() {
            self.cue(self.cues[i]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_stays_in_range_and_varies() {
        let mut rng = Rng::new(1);
        let values: Vec<f32> = (0..1000).map(|_| rng.next_f32()).collect();
        assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
        assert!(values.windows(2).any(|w| w[0] != w[1]));
    }

    #[test]
    #[ignore]
    #[allow(clippy::unwrap_used)]
    fn plays_every_hook_on_the_real_device() {
        let volumes = Arc::new(Volumes::default());
        volumes.set(mako_audio::Category::Master, 0.15);
        let mut sounds = Sounds::new(volumes, true, Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(500));
        let own = [0.0, 0.0, 0.0];
        sounds.set_listener(Vec3::new(0.0, 1.6, 0.0), 0.0);
        sounds.ui_click();
        sounds.net(
            &NetSound::Named {
                name: "random.pop".into(),
                at: [2.0, 0.0, 2.0],
                volume: 1.0,
                pitch: 1.0,
            },
            own,
        );
        sounds.net(&NetSound::OwnHurt, own);
        sounds.clicker(
            ClickSound::DigHit {
                block: [1, 0, 1],
                id: 3,
            },
            own,
            true,
        );
        sounds.clicker(
            ClickSound::Broke {
                block: [1, 0, 1],
                id: 3,
            },
            own,
            true,
        );
        sounds.clicker(ClickSound::Eat, own, true);
        sounds.net(
            &NetSound::BlockBroken {
                at: [3, 0, 0],
                block: 20,
            },
            own,
        );
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}
