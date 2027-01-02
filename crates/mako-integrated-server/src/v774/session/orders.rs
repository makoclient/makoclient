//! What commands do to one player.

use mako_protocol::v774::entities::clientbound as ent_cb;
use mako_protocol::v774::hud::clientbound as hud_cb;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::slot::Slot;
use mako_world_v774::AIR;

use super::super::chests::BlockKey;
use super::super::commands::{compound, string, who_it_is};
use super::super::mobs::DAMAGE_GENERIC_KILL;
use super::{LEVEL_EVENT_BLOCK_BREAK, Output, PlayerMode, Session, SessionError, experience_level};
use crate::v774::world::ServerWorld;

/// Game Event 3: a new game mode.
const EVENT_GAME_MODE: u8 = 3;
/// `entity.item.pickup` among the game's sounds, and how loud a command's items sound (recorded,
/// `1.21.11-own-commands/items`).
const SOUND_PICKUP: i32 = 870;
const PICKUP_VOLUME: f32 = 0.2;

/// Points from the start of a level to the next one.
fn level_cost(level: i32) -> i32 {
    let (from, to) = (level_start(level), level_start(level + 1));
    to.saturating_sub(from).max(1)
}

/// The points a level begins at (Minecraft Wiki, "Experience").
fn level_start(level: i32) -> i32 {
    let l = i64::from(level.max(0));
    let total = match l {
        0..=16 => l * l + 6 * l,
        17..=31 => (5 * l * l - 81 * l) / 2 + 360,
        _ => (9 * l * l - 325 * l) / 2 + 2220,
    };
    total.min(i64::from(i32::MAX / 2)) as i32
}

impl Session {
    /// The player's name as the server writes it into its messages: a click starts a whisper, and
    /// pointing at it shows who it is.
    pub fn chat_name(&self) -> Nbt {
        let name = &self.name;
        let whisper = compound(vec![
            ("action", string("suggest_command")),
            ("command", string(&format!("/tell {name} "))),
        ]);
        compound(vec![
            ("text", string(name)),
            ("insertion", string(name)),
            ("click_event", whisper),
            (
                "hover_event",
                who_it_is("minecraft:player", string(name), self.uuid),
            ),
        ])
    }

    /// The level, and the points on the way to the next.
    pub fn experience(&self) -> (i32, i32) {
        let (level, _) = experience_level(self.xp_total);
        (level, self.xp_total - level_start(level))
    }

    pub fn change_points(&mut self, by: i32, out: &mut Output) -> Result<(), SessionError> {
        if by >= 0 {
            return self.add_experience(by, out);
        }
        self.xp_total = self.xp_total.saturating_add(by).max(0);
        self.send_experience(out)
    }

    /// Sets the points on the way to the next level; false when the level has fewer.
    pub fn set_points(&mut self, points: i32, out: &mut Output) -> Result<bool, SessionError> {
        let (level, _) = self.experience();
        if points >= level_cost(level) {
            return Ok(false);
        }
        self.xp_total = level_start(level) + points;
        self.send_experience(out)?;
        Ok(true)
    }

    /// Another level, with the bar as full as before.
    pub fn set_level(&mut self, level: i32, out: &mut Output) -> Result<(), SessionError> {
        let (old, points) = self.experience();
        let level = level.clamp(0, 21_000);
        let share = f64::from(points) / f64::from(level_cost(old));
        let points = (share * f64::from(level_cost(level))).floor() as i32;
        self.xp_total = level_start(level) + points.min(level_cost(level) - 1);
        self.send_experience(out)
    }

    pub fn change_mode(&mut self, mode: PlayerMode, out: &mut Output) -> Result<(), SessionError> {
        self.previous_mode = Some(self.mode);
        self.mode = mode;
        self.digging = None;
        self.vitals.reset_fall();
        self.last_move = None;
        let abilities = play_cb::PlayerAbilities {
            flags: mode.abilities(false),
            flying_speed: 0.05,
            walking_speed: 0.1,
        };
        out.send(&abilities)?;
        out.send_all(&ent_cb::PlayerInfoUpdate {
            actions: ent_cb::ACTION_UPDATE_GAME_MODE,
            entries: vec![ent_cb::PlayerInfoEntry {
                uuid: self.uuid,
                name: None,
                properties: Vec::new(),
                chat_session: None,
                game_mode: Some(i32::from(mode.id())),
                listed: None,
                latency: None,
                display_name: None,
                list_order: None,
                show_hat: None,
            }],
        })?;
        out.send(&play_cb::GameEvent {
            reason: EVENT_GAME_MODE,
            value: f32::from(mode.id()),
        })?;
        out.send(&abilities)?;
        if mode.mortal() {
            self.send_health(out)?;
        }
        Ok(())
    }

    /// Puts as much of the stack into the inventory as fits; what is left is handed back.
    pub fn give(&mut self, stack: Slot, out: &mut Output) -> Result<Slot, SessionError> {
        let (changed, rest) = self.inventory.insert_stack(stack, &self.config.items);
        if !changed.is_empty() {
            let pitch = self.rng.triangle(1.4) as f32 + 2.0;
            self.play_sound(SOUND_PICKUP, PICKUP_VOLUME, pitch, out);
        }
        self.send_slot_updates(&changed, out)?;
        Ok(rest)
    }

    /// Takes items out of the inventory, at most `most` of them; `most` 0 only counts.
    pub fn take_items(
        &mut self,
        item: Option<i32>,
        most: Option<i32>,
        out: &mut Output,
    ) -> Result<i32, SessionError> {
        let mut found = 0;
        let mut changed = Vec::new();
        for (menu, slot) in self.inventory.player_slots.iter_mut().enumerate() {
            if slot.is_empty() || item.is_some_and(|item| item != slot.item_id) {
                continue;
            }
            let left = match most {
                Some(0) => slot.count,
                Some(most) => most - found,
                None => slot.count,
            };
            let taken = left.min(slot.count);
            found += taken;
            if taken > 0 && most != Some(0) {
                slot.count -= taken;
                if slot.count <= 0 {
                    *slot = Slot::empty();
                }
                changed.push(menu);
            }
        }
        self.send_slot_updates(&changed, out)?;
        Ok(found)
    }

    pub fn put_at(
        &mut self,
        position: [f64; 3],
        look: Option<[f32; 2]>,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.is_sleeping() {
            self.wake(world, out)?;
        }
        if let Some([yaw, pitch]) = look {
            self.yaw = yaw;
            self.pitch = pitch.clamp(-90.0, 90.0);
        }
        self.vitals.reset_fall();
        self.last_move = None;
        self.moved(position, None, false, world, out)?;
        if self.is_streamed() {
            // Without ground a guest falls, and ground that comes later does not stop it.
            self.stream_chunks(world, out)?;
        }
        self.send_position(out)
    }

    /// A block breaks and drops itself and what it held.
    pub fn break_open(
        &mut self,
        state: u32,
        held: Vec<Slot>,
        pos: BlockPos,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if state == AIR {
            return Ok(());
        }
        out.send_all(&hud_cb::LevelEvent {
            event: LEVEL_EVENT_BLOCK_BREAK,
            location: pos,
            data: state as i32,
            global: false,
        })?;
        for stack in held {
            self.drop_at(stack, pos, out);
        }
        self.drop_block_items(state, pos, out);
        Ok(())
    }

    /// The block at `key`, whose window may be open, is not there any more.
    pub fn chest_gone(&mut self, key: BlockKey, out: &mut Output) -> Result<(), SessionError> {
        let open = match self.chest {
            Some((_, storage)) => storage.keys().any(|open| open == key),
            None => self.crafting.table() == Some(key),
        };
        if !open {
            return Ok(());
        }
        self.shut_window(out)?;
        self.send_inventory(out)
    }

    /// Dies whatever the game mode, as by `/kill`.
    pub fn end(&mut self, out: &mut Output) -> Result<(), SessionError> {
        if self.vitals.dead {
            return Ok(());
        }
        out.woken |= self.sleep.is_some();
        self.vitals.health = 0.0;
        self.vitals.dead = true;
        out.send_all(&hud_cb::DamageEvent {
            entity_id: self.entity_id,
            source_type_id: DAMAGE_GENERIC_KILL,
            source_cause_id: None,
            source_direct_id: None,
            source_position: None,
        })?;
        self.send_death(DAMAGE_GENERIC_KILL, 0.0, out)?;
        self.send_health(out)?;
        self.drop_inventory(out)
    }
}
