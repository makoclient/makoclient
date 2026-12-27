//! Which signed player messages the client counts, and which it says it has seen with its next own
//! chat line.
//!
//! Recorded on the real client with signed messages of up to three senders (`senders.json` and
//! `signed.json` in `scenarios/1.21.11-network`, Oracle traces runs 52154003505 and 52151294146).
//! The real client also checks the certificate behind a session with Mojang's keys and forgets a
//! session that fails (`session_changes` in run 52147933219); we take every session the server
//! sends.

use std::collections::HashMap;

use super::chat_sign::{LastSeenTracker, SignatureCache, verify_chat_signature};
use super::entities::clientbound::{ChatSessionData, PlayerInfoRemove, PlayerInfoUpdate};
use super::hud::clientbound::{DeleteChat, PlayerChat};
use super::hud::{FilterMask, PackedSignature, SIGNATURE_LEN};
use crate::{Error, Result};

/// The most players whose sessions are kept.
const MAX_SENDERS: usize = 65_536;

/// The messages one player signed in one session.
struct Chain {
    session: ChatSessionData,
    last_index: Option<i32>,
    last_signature: Option<Box<[u8; SIGNATURE_LEN]>>,
    /// One message was unsigned, badly signed or out of order: none after it is seen until the
    /// player has a new session.
    broken: bool,
}

#[derive(Default)]
pub struct SeenChat {
    pub tracker: LastSeenTracker,
    signatures: SignatureCache,
    /// The players the server told the client about, with their chat sessions.
    senders: HashMap<u128, Option<Chain>>,
    enforced: bool,
}

impl SeenChat {
    /// Join Game; `enforced` is whether the server enforces secure chat.
    pub fn join(&mut self, enforced: bool) {
        self.tracker.reset();
        self.signatures.clear();
        self.enforced = enforced;
    }

    /// The server takes the player out of the world.
    pub fn leave(&mut self) {
        self.senders.clear();
    }

    pub fn players(&mut self, packet: &PlayerInfoUpdate) {
        for entry in &packet.entries {
            // Only the entry that adds a player has its name.
            if entry.name.is_some() && self.senders.len() < MAX_SENDERS {
                self.senders.entry(entry.uuid).or_default();
            }
            let (Some(chain), Some(session)) =
                (self.senders.get_mut(&entry.uuid), &entry.chat_session)
            else {
                continue;
            };
            if chain.as_ref().map(|chain| &chain.session) != session.as_ref() {
                *chain = session.clone().map(|session| Chain {
                    session,
                    last_index: None,
                    last_signature: None,
                    broken: false,
                });
            }
        }
    }

    pub fn players_gone(&mut self, packet: &PlayerInfoRemove) {
        for uuid in &packet.players {
            self.senders.remove(uuid);
        }
    }

    /// A player message. One that names a signature the client does not have ends the connection.
    pub fn message(&mut self, chat: &PlayerChat) -> Result<()> {
        let previous = chat
            .previous_messages
            .iter()
            .map(|packed| self.signatures.resolve(packed))
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::InvalidPacket)?;
        if let Some(seen) = self.judge(chat, &previous)
            && let Some(signature) = chat.signature.as_deref()
        {
            self.tracker.add_pending(*signature, seen);
        }
        self.signatures
            .push_message(&chat.previous_messages, chat.signature.as_deref());
        Ok(())
    }

    /// Whether the message is seen, or nothing when it does not even count.
    fn judge(&mut self, chat: &PlayerChat, previous: &[[u8; SIGNATURE_LEN]]) -> Option<bool> {
        let signature = chat.signature.as_ref();
        let chain = match self.senders.get_mut(&chat.sender) {
            None => return signature.map(|_| false),
            Some(None) => return signature.filter(|_| self.enforced).map(|_| false),
            Some(Some(chain)) => chain,
        };
        let Some(signature) = signature else {
            chain.broken = true;
            return None;
        };
        if chain.last_signature.as_ref() != Some(signature) {
            chain.broken |= !chain.goes_on_with(chat, signature, previous);
            chain.last_index = Some(chat.index);
            chain.last_signature = Some(signature.clone());
        }
        Some(!chain.broken && chat.filter_mask == FilterMask::PassThrough)
    }

    /// Delete Chat: a message the server was not told about yet leaves the list, one it was told
    /// about stays. The packet gets the whole signature; a place that holds none ends the
    /// connection.
    pub fn delete(&mut self, packet: &mut DeleteChat) -> Result<()> {
        let signature = self
            .signatures
            .resolve(&packet.signature)
            .ok_or(Error::InvalidPacket)?;
        self.tracker.ignore_pending(&signature);
        packet.signature = PackedSignature::Full(Box::new(signature));
        Ok(())
    }
}

impl Chain {
    fn goes_on_with(
        &self,
        chat: &PlayerChat,
        signature: &[u8; SIGNATURE_LEN],
        previous: &[[u8; SIGNATURE_LEN]],
    ) -> bool {
        self.last_index.is_none_or(|last| chat.index > last)
            && verify_chat_signature(
                &self.session.key_bytes,
                chat.sender,
                self.session.uuid,
                chat.index,
                chat.salt,
                chat.timestamp,
                &chat.plain_message,
                previous,
                signature,
            )
            .unwrap_or(false)
    }
}
