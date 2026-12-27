//! The original's map editor, ported piece by piece
//! (`research/phase8-editor/README.txt` has the plan).
//!
//! * [`deflate`]: the zlib 1.1.4 deflater AA.exe links, which compresses
//!   map chunks (`aa_formats::zlib_deflate`, the workspace's one deflater).
//! * [`map_file`]: the map file writer, the inverse of the map reader
//!   (`aa_mapworld::MapArchive`), built on the workspace's one chunk file
//!   writer (`aa_metagame::chunk_file`) and proven on every shipped map
//!   (`tests/shipped_maps.rs`).
//! * [`height`]: native `HEIGHT_MAP` and `MOUNTAIN_HEIGHT_MAP` codec, height
//!   brushes (Raise, Lower, Plateau, Smooth), slope propagation, and water
//!   level / waterbed depth editing.
//! * [`actors`]: native `DYNAMIC_THINGS`, `DYNAMIC_THINGS_INDEX`, and `IDMGR`
//!   placement movement, rotation, ground snapping, deletion, cloning, and
//!   named `GArea` placement editing.
//! * [`triggers`]: native `TRIGGERS`, `MAPSTRINGS`, `UPDATABLES`, `GArea`,
//!   `GCamera`, `OBJECTIVES`, and `KINGDOMS` schema, lossless codec, and
//!   editing operations.
//! * [`terrain`]: unified scenario [`terrain::Document`] combining terrain
//!   variations, heights, water, placements, map areas, and triggers with
//!   symmetric undo/redo and verified `.RMP` round-tripping.
#![forbid(unsafe_code)]
pub use aa_formats::zlib_deflate as deflate;
pub mod actors;
pub mod height;
pub mod map_file;
pub mod scenario;
pub mod terrain;
pub mod triggers;
