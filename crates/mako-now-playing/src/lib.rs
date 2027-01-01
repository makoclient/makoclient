//! What the system says is playing, from any player, and the timed lyrics of it. Nothing here knows
//! the game: two threads send what changed, and the game reads that without waiting.

mod cover;
mod lrc;
mod lrclib;
mod query;
mod system;
mod watch;

pub use cover::{COVER_SIDE, Cover};
pub use lrc::{Line, Lyrics};
pub use lrclib::{Finder, Found};
pub use system::{Place, Seen};
pub use watch::{Clock, Song, Update, Watcher};
