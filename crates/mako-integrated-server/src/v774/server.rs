use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use mako_protocol::packet::Packet;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::{BlockUpdate, KeepAlive};

use super::session::{Output, Phase, ServerConfig, Session};
use super::world::{FlatBlocks, FlatWorld};
use crate::error::ServerError;

const TICK: Duration = Duration::from_millis(50);
const KEEP_ALIVE_TICKS: u64 = 300;

enum Inbound {
    Open(u64, Sender<Vec<u8>>),
    Packet(u64, Vec<u8>),
    Close(u64),
    SetBlock(BlockPos, u32),
    Shutdown,
}

pub struct LocalConnection {
    peer: u64,
    to_server: Sender<Inbound>,
    from_server: Receiver<Vec<u8>>,
}

impl LocalConnection {
    pub fn send(&self, payload: Vec<u8>) -> Result<(), ServerError> {
        self.to_server
            .send(Inbound::Packet(self.peer, payload))
            .map_err(|_| ServerError::Disconnected)
    }

    pub fn try_recv(&self) -> Result<Option<Vec<u8>>, ServerError> {
        match self.from_server.try_recv() {
            Ok(payload) => Ok(Some(payload)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(ServerError::Disconnected),
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Vec<u8>, ServerError> {
        match self.from_server.recv_timeout(timeout) {
            Ok(payload) => Ok(payload),
            Err(RecvTimeoutError::Timeout) => Err(ServerError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(ServerError::Disconnected),
        }
    }
}

impl Drop for LocalConnection {
    fn drop(&mut self) {
        let _ = self.to_server.send(Inbound::Close(self.peer));
    }
}

pub struct LocalServer {
    inbox: Sender<Inbound>,
    next_peer: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl LocalServer {
    pub fn spawn(config: ServerConfig, blocks: FlatBlocks) -> Result<Self, ServerError> {
        let (inbox, rx) = crossbeam_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("mako-integrated-server-v774".into())
            .spawn(move || thread_main(rx, config, blocks))
            .map_err(ServerError::Spawn)?;
        Ok(Self {
            inbox,
            next_peer: Arc::new(AtomicU64::new(1)),
            thread: Some(thread),
        })
    }

    pub fn connect(&self) -> Result<LocalConnection, ServerError> {
        let peer = self.next_peer.fetch_add(1, Ordering::Relaxed);
        let (tx, from_server) = crossbeam_channel::unbounded();
        self.inbox
            .send(Inbound::Open(peer, tx))
            .map_err(|_| ServerError::Disconnected)?;
        Ok(LocalConnection {
            peer,
            to_server: self.inbox.clone(),
            from_server,
        })
    }

    pub fn set_block(&self, pos: BlockPos, state: u32) -> Result<(), ServerError> {
        self.inbox
            .send(Inbound::SetBlock(pos, state))
            .map_err(|_| ServerError::Disconnected)
    }

    pub fn shutdown(mut self) -> Result<(), ServerError> {
        self.inbox
            .send(Inbound::Shutdown)
            .map_err(|_| ServerError::Disconnected)?;
        if let Some(thread) = self.thread.take() {
            thread.join().map_err(|_| ServerError::Join)?;
        }
        Ok(())
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        let _ = self.inbox.send(Inbound::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Peer {
    session: Session,
    tx: Sender<Vec<u8>>,
}

struct State {
    config: ServerConfig,
    world: FlatWorld,
    peers: HashMap<u64, Peer>,
    tick: u64,
}

impl State {
    fn broadcast(&mut self, payloads: &[Vec<u8>]) {
        for peer in self
            .peers
            .values()
            .filter(|p| p.session.phase() == Phase::Play)
        {
            for payload in payloads {
                let _ = peer.tx.send(payload.clone());
            }
        }
    }

    fn packet(&mut self, id: u64, payload: &[u8]) {
        let online = self
            .peers
            .values()
            .filter(|p| p.session.phase() == Phase::Play)
            .count();
        let Some(peer) = self.peers.get_mut(&id) else {
            return;
        };
        peer.session.set_online(online);
        let mut out = Output::default();
        match peer.session.handle(payload, &mut self.world, &mut out) {
            Ok(()) => {
                self.broadcast(&out.broadcast);
                if let Some(peer) = self.peers.get(&id) {
                    for payload in out.own {
                        if peer.tx.send(payload).is_err() {
                            self.peers.remove(&id);
                            return;
                        }
                    }
                }
            }
            Err(_) => {
                self.peers.remove(&id);
            }
        }
    }

    fn set_block(&mut self, pos: BlockPos, state: u32) {
        if self.world.set_block(pos.x, pos.y, pos.z, state)
            && let Ok(payload) = (BlockUpdate {
                location: pos,
                block_state: state as i32,
            })
            .encode()
        {
            self.broadcast(&[payload]);
        }
    }

    fn tick(&mut self) {
        self.tick += 1;
        if self.tick.is_multiple_of(KEEP_ALIVE_TICKS)
            && let Ok(payload) = (KeepAlive {
                id: self.tick as i64,
            })
            .encode()
        {
            self.broadcast(&[payload]);
        }
    }

    fn handle(&mut self, message: Inbound) -> bool {
        match message {
            Inbound::Open(id, tx) => {
                self.peers.insert(
                    id,
                    Peer {
                        session: Session::new(self.config.clone()),
                        tx,
                    },
                );
            }
            Inbound::Packet(id, payload) => self.packet(id, &payload),
            Inbound::Close(id) => {
                self.peers.remove(&id);
            }
            Inbound::SetBlock(pos, state) => self.set_block(pos, state),
            Inbound::Shutdown => return false,
        }
        true
    }
}

fn thread_main(rx: Receiver<Inbound>, config: ServerConfig, blocks: FlatBlocks) {
    let mut state = State {
        world: FlatWorld::new(config.dimension, blocks.classic_layers()),
        config,
        peers: HashMap::new(),
        tick: 0,
    };
    let mut next = Instant::now() + TICK;
    loop {
        let now = Instant::now();
        if now >= next {
            state.tick();
            next = if now.saturating_duration_since(next) > Duration::from_millis(250) {
                now + TICK
            } else {
                next + TICK
            };
            continue;
        }
        match rx.recv_timeout(next.saturating_duration_since(now)) {
            Ok(message) => {
                if !state.handle(message) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
