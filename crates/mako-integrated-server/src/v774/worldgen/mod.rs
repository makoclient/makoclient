//! Vanilla 1.21.11 world generation, built clean-room (see
//! `docs/plans/2026-12-10-vanilla-worldgen.md`). Milestone M1: the terrain shape (stone, air,
//! water) from the noise router in the player's own jar.
//!
//! No game code was read for this. Each module names its public sources; the oracle in
//! `tools/worldgen-oracle` checks the result against the real server block by block.
//! `terrain.rs` stays the generator the game uses until this one matches 100 %.

pub mod chunk;
pub mod data;
pub mod density;
pub mod md5;
pub mod noise;
pub mod rng;

pub use chunk::{AIR, FLUID, LAVA, SOLID, ShapeGenerator};
pub use data::WorldgenData;
pub use density::{BlendedSeed, Options};
pub use rng::seed_from_text;
