use super::Seen;

/// This system has no open way to ask what plays.
pub struct Player;

impl Player {
    pub fn open() -> std::io::Result<Self> {
        Ok(Self)
    }

    pub fn read(&mut self) -> Option<Seen> {
        None
    }

    pub fn cover(&mut self) -> Option<Vec<u8>> {
        None
    }
}
