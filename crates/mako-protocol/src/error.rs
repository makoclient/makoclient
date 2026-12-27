use std::io;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io error: {0}")]
    Io(io::Error),
    #[error("unexpected end of input")]
    UnexpectedEof,
    #[error("var int or var long is too long")]
    VarIntTooLong,
    #[error("negative length {0}")]
    NegativeLength(i64),
    #[error("string is not valid utf-8")]
    InvalidUtf8,
    #[error("string too long: {len} exceeds {max}")]
    StringTooLong { len: usize, max: usize },
    #[error("byte array too long: {len} exceeds {max}")]
    ArrayTooLong { len: usize, max: usize },
    #[error("frame too large: {0} bytes")]
    FrameTooLarge(usize),
    #[error("decompressed packet too large: {0} bytes")]
    DecompressedTooLarge(usize),
    #[error("decompressed length {actual} does not match declared {declared}")]
    DecompressedLengthMismatch { declared: usize, actual: usize },
    #[error("zlib error: {0}")]
    Zlib(io::Error),
    #[error("unexpected packet id {got:#04x}, expected {expected:#04x}")]
    UnexpectedPacket { expected: i32, got: i32 },
    #[error("invalid next state {0}")]
    InvalidNextState(i32),
    #[error("trailing bytes after packet: {0}")]
    TrailingBytes(usize),
    #[error("invalid status response: {0}")]
    InvalidStatus(serde_json::Error),
    #[error("pong payload does not match ping")]
    PongMismatch,
    #[error("could not resolve or connect to {0}")]
    Connect(String),
    #[error("invalid chunk data: {0}")]
    InvalidChunk(&'static str),
    #[error("chunk data length {actual} does not match expected {expected}")]
    ChunkDataLength { expected: usize, actual: usize },
    #[error("too many entries: {len} exceeds {max}")]
    TooManyEntries { len: usize, max: usize },
    #[error("invalid block state {0}")]
    InvalidBlockState(i32),
    #[error("invalid entity action {0}")]
    InvalidEntityAction(i32),
    #[error("invalid digging status {0}")]
    InvalidDigStatus(u8),
    #[error("invalid use entity action {0}")]
    InvalidUseAction(i32),
    #[error("invalid player list action {0}")]
    InvalidPlayerListAction(i32),
    #[error("invalid {what} {value}")]
    InvalidAction { what: &'static str, value: i32 },
    #[error("nbt nesting is too deep")]
    NbtTooDeep,
    #[error("slot nesting is too deep")]
    SlotTooDeep,
    #[error("invalid nbt: {0}")]
    InvalidNbt(&'static str),
    #[error("login rejected: {0}")]
    LoginDisconnected(String),
    #[error("this server needs a Microsoft account; sign in from the launcher")]
    EncryptionRequired,
    #[error("server sent an invalid public key")]
    InvalidPublicKey,
    #[error("invalid chat signing private key")]
    InvalidPrivateKey,
    #[error("could not sign the chat message")]
    ChatSigning,
    #[error("could not encrypt the login reply")]
    Encryption,
    #[error("the system random number generator failed")]
    Random,
    #[error("server asked for encryption twice")]
    EncryptionRepeated,
    #[error("could not verify the session: {0}")]
    SessionJoin(String),
    #[error("too many login packets")]
    LoginTooLong,
    #[error("connection closed")]
    ConnectionClosed,
    #[error("unknown {state} packet id {id:#04x}")]
    UnknownPacket { state: &'static str, id: i32 },
    #[error("the server moves the client to {host}:{port}")]
    Transferred { host: String, port: i32 },
    #[error("this server requires accepting its code of conduct")]
    CodeOfConductRequired(String),
    #[error("configuration took too long")]
    ConfigurationTooLong,
    #[error("The server sent an invalid packet")]
    InvalidPacket,
    #[error("disconnected: {0}")]
    Kicked(String),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            Error::UnexpectedEof
        } else {
            Error::Io(e)
        }
    }
}
