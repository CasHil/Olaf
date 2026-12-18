//! Olaf: Overly Lightweight Acoustic Fingerprinting, ported from C to Rust.
//!
//! This crate is a faithful port of the C core in `src/` (the FFT pipeline,
//! the LMDB index, the matcher and the CSV cache) and of the standalone raw
//! audio CLI `olaf_c` (`src/olaf.c`). It keeps the extraction profile, hash
//! layout and on-disk database format, so an index written by one version
//! can be queried by the other.
//!
//! Copyright (C) 2019-2025 Joren Six. Licensed under the GNU Affero General
//! Public License, version 3 or later. See `LICENSE` in the repository root.

pub mod cfmt;
pub mod config;
pub mod db;
pub mod ep_extractor;
pub mod features;
pub mod fp_extractor;
pub mod hash_table;
pub mod matcher;
pub mod max_filter;
pub mod out;
pub mod pffft;
pub mod processor;
pub mod reader;
pub mod spectral;
pub mod window;
pub mod writers;
