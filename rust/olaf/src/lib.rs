// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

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
