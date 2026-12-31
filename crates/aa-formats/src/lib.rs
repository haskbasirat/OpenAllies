//! Checked, read-only readers for the locally recovered game formats.
//!
//! This crate implements the **uncompressed TGCK version 2 RWD** container
//! and, in [`nif`], the NiStream conventions used by AA.exe to read NIF files.

#![forbid(unsafe_code)]

pub mod nif;
pub mod rwd;
pub mod zlib_deflate;

pub use rwd::{ArchiveError, Chunk, Entry, RwdArchive};
