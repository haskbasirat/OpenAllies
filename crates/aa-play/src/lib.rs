//! Playable Axis & Allies battle simulation.
//!
//! Behaviour-faithful, not byte-exact: every system follows the original
//! game's logic (as read from AA.exe and the exact ports in the other crates)
//! and every number comes from the original rules data, but the arithmetic is
//! plain `f32` and the data layout is our own. Nothing the original does not
//! have is added. A system can later be replaced by an exact port.
//!
//! Coordinates are native: X/Y on the ground, Z up, metres. Angles are radians
//! measured like the original facing (see `world::Facing`).
//!
//! Module ownership while the game is being built (one owner per file):
//! - data, map, setup, economy, production, deploy, supply: the core owner
//! - path, movement, formation: the movement owner
//! - combat, morale: the combat owner
//! - ai, victory: the opponent owner
//! - world, sim, lib: shared types; change only by agreement

pub mod ai;
pub mod books;
pub mod combat;
pub mod data;
pub mod deploy;
pub mod economy;
pub mod formation;
pub mod ground;
pub mod map;
pub mod morale;
pub mod movement;
pub mod path;
pub mod production;
pub mod setup;
pub mod sim;
pub mod supply;
pub mod victory;
pub mod world;

pub use data::{Def, DefClass, DefId, GameData};
pub use map::GameMap;
pub use setup::{PlayerSetup, SkirmishSetup};
pub use world::*;

/// The original simulation rate: 16 ticks per second (aa_simulation::NativeClock).
pub const TICKS_PER_SECOND: u32 = 16;
pub const DT: f32 = 1.0 / TICKS_PER_SECOND as f32;
pub mod mapgen;
/// Fog of war (appended by the UI/fog owner).
pub mod fog;
/// The aa-zones engine bound to the battle: fog and supply zones (fog owner).
pub mod zones;
/// The earlier f32 fog, kept for the comparison tests (fog owner).
pub mod fog_legacy;
/// HUD player orders (appended by the UI owner).
pub mod player_orders;
/// The native actor commands with no battle system of their own (orders lane).
pub mod orders;
/// Generals' special operations (appended by the combat owner).
pub mod special_ops;
/// Parity trace: the S-log emulation and per-tick digests (core owner).
pub mod trace;
/// Native GTIDs beside the aa-play indices (core owner).
pub mod ids;
/// The world-RNG draws of creating and restoring things (core owner).
pub mod creation;
mod hq;
/// (core) a transport that flies in, its flight and the fall of its cargo.
pub mod transport;
/// The native world queues of one update and their leaves (core owner).
pub mod scheduler;
/// DynamicDoodad deferred updates 0x5902C0 / 0x58FA30 (core owner).
pub mod doodad;
/// The Character component in the simulation (core owner).
pub mod character;
/// The kingdoms' statistics and snapshots, the score screen's data (core owner).
pub mod statistics;
/// BuilderComponent::BuildActor for the construct order (core owner).
pub mod construct;
/// The DenizenComponent of airfields and carriers (core owner).
pub mod denizen;
/// aa-mind's Mind arena hosted for aa-play actors (core owner).
pub mod minds;
/// The map's scripted triggers on the aa-triggers port (scenarios owner).
pub mod triggers;
// film-sources: a saved game's world (`aa_mapworld::saved_world`).
pub mod saved_world;
/// Writing a saved game (GWorld's Save 0x4F2DB0), in part.
pub mod saved_write;
/// Opt-in per-subsystem tick profiler and optional Tracy spans.
pub mod perf_trace;
