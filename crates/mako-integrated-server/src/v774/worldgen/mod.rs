//! Vanilla 1.21.11 world generation, built clean-room (see
//! `docs/plans/2026-12-10-vanilla-worldgen.md`). Milestone M1: the terrain shape (stone, air,
//! water) from the noise router in the player's own jar. Milestone M2: biomes from the
//! multi-noise parameter list (data generator report) and the per-block biome zoom.
//!
//! No game code was read for this. Each module names its public sources; the oracle in
//! `tools/worldgen-oracle` checks the result against the real server block by block.
//! `terrain.rs` stays the generator the game uses unless `MAKO_VANILLA_WORLDGEN=1`.

pub mod biome;
pub mod chunk;
pub mod climate;
pub mod data;
pub mod decorate;
pub mod density;
pub mod md5;
pub mod noise;
pub mod rng;
pub mod zoom;

pub use biome::BiomeTable;
pub use chunk::{AIR, FLUID, LAVA, SOLID, ShapeGenerator};
pub use climate::{BiomeEval, BiomeSource};
pub use data::WorldgenData;
pub use density::{BlendedSeed, Options};
pub use rng::seed_from_text;
pub use zoom::{zoom, zoom_seed};
