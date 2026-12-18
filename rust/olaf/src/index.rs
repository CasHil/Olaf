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

//! What the matcher and the writers need from an index. The LMDB index
//! (`db::Db`) and the in-memory index (`mem::MemDb`) both provide it, as
//! `olaf_db.c` and `olaf_db_mem.c` both implement `olaf_db.h`.

use crate::meta::Metadata;

/// Lookups (`olaf_db_find`, `olaf_db_find_meta_data`).
pub trait Index {
    /// Writes the posting values (`t1 << 32 | id`) of keys in
    /// `start..=stop` to `results` and returns how many it wrote.
    fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize;

    /// The metadata of recording `id`, if the index knows it.
    fn find_meta_data(&mut self, id: u32) -> Option<Metadata>;
}

/// Writes (`olaf_db_store`, `olaf_db_store_meta_data`).
pub trait Store {
    /// Adds postings: `values[i]` under `keys[i]`.
    fn store(&mut self, keys: &[u64], values: &[u64]);

    /// Records the metadata of recording `id`.
    fn store_meta_data(&mut self, id: u32, meta: &Metadata);
}
