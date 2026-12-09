use std::io::BufReader;
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use mako_protocol::frame::FrameCodec;

use super::server::{LocalConnection, LocalServer};
use crate::error::ServerError;

pub const DEFAULT_PORT: u16 = 25565;
const READ_TIMEOUT: Duration = Duration::from_secs(35);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(50);
const OUTBOUND_WAIT: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostConfig {
    pub bind: SocketAddr,
    pub max_players: usize,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self::localhost(DEFAULT_PORT)
    }
}

impl HostConfig {
    pub fn localhost(port: u16) -> Self {
        Self {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            max_players: 8,
        }
    }

    pub fn lan(port: u16) -> Self {
        Self {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
            max_players: 8,
        }
    }
}

pub struct TcpHost {
    server: Option<Arc<LocalServer>>,
    local_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TcpHost {
    pub fn start(server: LocalServer, config: HostConfig) -> Result<Self, ServerError> {
        let listener = TcpListener::bind(config.bind).map_err(ServerError::Spawn)?;
        listener.set_nonblocking(true).map_err(ServerError::Spawn)?;
        let local_addr = listener.local_addr().map_err(ServerError::Spawn)?;
        let stop = Arc::new(AtomicBool::new(false));
        let server = Arc::new(server);
        let acceptor = Acceptor {
            listener,
            server: server.clone(),
            stop: stop.clone(),
            players: Arc::new(AtomicUsize::new(0)),
            max_players: config.max_players,
        };
        let thread = std::thread::Builder::new()
            .name("mako-host-accept".into())
            .spawn(move || acceptor.run())
            .map_err(ServerError::Spawn)?;
        Ok(Self {
            server: Some(server),
            local_addr,
            stop,
            thread: Some(thread),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn server(&self) -> Option<&LocalServer> {
        self.server.as_deref()
    }

    pub fn stop(mut self) -> Result<(), ServerError> {
        self.shutdown_inner()
    }

    fn shutdown_inner(&mut self) -> Result<(), ServerError> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().map_err(|_| ServerError::Join)?;
        }
        self.server.take();
        Ok(())
    }
}

impl Drop for TcpHost {
    fn drop(&mut self) {
        let _ = self.shutdown_inner();
    }
}

struct Acceptor {
    listener: TcpListener,
    server: Arc<LocalServer>,
    stop: Arc<AtomicBool>,
    players: Arc<AtomicUsize>,
    max_players: usize,
}

impl Acceptor {
    fn run(self) {
        while !self.stop.load(Ordering::Relaxed) {
            match self.listener.accept() {
                Ok((stream, _)) => self.admit(stream),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(POLL);
                }
                Err(_) => std::thread::sleep(POLL),
            }
        }
    }

    fn admit(&self, stream: TcpStream) {
        if self.players.load(Ordering::Relaxed) >= self.max_players {
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
        let Ok(connection) = self.server.connect() else {
            return;
        };
        if bridge(stream, connection, self.stop.clone(), self.players.clone()).is_err() {
            self.players.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

fn bridge(
    stream: TcpStream,
    connection: LocalConnection,
    stop: Arc<AtomicBool>,
    players: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let reader_stream = stream.try_clone()?;
    let connection = Arc::new(connection);
    players.fetch_add(1, Ordering::Relaxed);
    let done = Arc::new(AtomicBool::new(false));

    let upstream = connection.clone();
    let upstream_done = done.clone();
    let upstream_players = players.clone();
    let shutdown_stream = stream.try_clone()?;
    std::thread::Builder::new()
        .name("mako-host-read".into())
        .spawn(move || {
            let codec = FrameCodec::new();
            let mut reader = BufReader::new(reader_stream);
            while let Ok(payload) = codec.read_frame(&mut reader) {
                if upstream.send(payload).is_err() {
                    break;
                }
            }
            upstream_done.store(true, Ordering::Relaxed);
            upstream_players.fetch_sub(1, Ordering::Relaxed);
            let _ = shutdown_stream.shutdown(Shutdown::Both);
        })?;

    std::thread::Builder::new()
        .name("mako-host-write".into())
        .spawn(move || {
            let codec = FrameCodec::new();
            let mut writer = stream;
            while !done.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                match connection.recv_timeout(OUTBOUND_WAIT) {
                    Ok(payload) => {
                        if codec.write_frame(&mut writer, &payload).is_err() {
                            break;
                        }
                    }
                    Err(ServerError::Timeout) => {}
                    Err(_) => break,
                }
            }
            let _ = writer.shutdown(Shutdown::Both);
        })?;
    Ok(())
}
