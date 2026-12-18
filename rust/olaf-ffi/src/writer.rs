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

//! `olaf_fp_db_writer.h`: buffers postings and writes them to the index.

use olaf_core::fp_extractor::hash;

use crate::db::{olaf_db_delete, olaf_db_store, OlafDb};
use crate::extractors::OlafFingerprints;

/// C's `OLAF_FP_DB_WRITER_CAPACITY`.
const CAPACITY: usize = 1 << 12;

/// `Olaf_FP_DB_Writer`.
pub struct OlafFpDbWriter {
    keys: Vec<u64>,
    values: Vec<u64>,
    db: *mut OlafDb,
    audio_file_identifier: u32,
}

impl OlafFpDbWriter {
    fn flush(&mut self, store: bool) {
        if self.keys.is_empty() {
            return;
        }
        // SAFETY: the database outlives the writer; keys and values have the
        // same length.
        unsafe {
            if store {
                olaf_db_store(
                    self.db,
                    self.keys.as_mut_ptr(),
                    self.values.as_mut_ptr(),
                    self.keys.len(),
                );
            } else {
                olaf_db_delete(
                    self.db,
                    self.keys.as_mut_ptr(),
                    self.values.as_mut_ptr(),
                    self.keys.len(),
                );
            }
        }
        self.keys.clear();
        self.values.clear();
    }

    fn append(&mut self, fingerprints: &mut OlafFingerprints, store: bool) {
        // SAFETY: the caller passes fingerprint_index fingerprints.
        for f in unsafe { fingerprints.to_core() } {
            if self.keys.len() == CAPACITY {
                self.flush(store);
            }
            self.keys.push(hash(&f));
            let t1 = f.time_index1 as i64 as u64;
            self.values
                .push((t1 << 32).wrapping_add(u64::from(self.audio_file_identifier)));
        }
        fingerprints.fingerprint_index = 0;
    }
}

/// A writer for recording `audio_file_identifier`.
#[no_mangle]
pub extern "C" fn olaf_fp_db_writer_new(
    db: *mut OlafDb,
    audio_file_identifier: u32,
) -> *mut OlafFpDbWriter {
    Box::into_raw(Box::new(OlafFpDbWriter {
        keys: Vec::with_capacity(CAPACITY),
        values: Vec::with_capacity(CAPACITY),
        db,
        audio_file_identifier,
    }))
}

/// Buffers postings to store, and clears the batch.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_db_writer_store(
    writer: *mut OlafFpDbWriter,
    fingerprints: *mut OlafFingerprints,
) {
    // SAFETY: the caller passes a live writer and batch.
    unsafe { (*writer).append(&mut *fingerprints, true) };
}

/// Buffers postings to delete, and clears the batch.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_db_writer_delete(
    writer: *mut OlafFpDbWriter,
    fingerprints: *mut OlafFingerprints,
) {
    // SAFETY: the caller passes a live writer and batch.
    unsafe { (*writer).append(&mut *fingerprints, false) };
}

/// Writes (stores or deletes) what is buffered, then frees the writer.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_db_writer_destroy(writer: *mut OlafFpDbWriter, store: bool) {
    // SAFETY: the caller passes a writer from olaf_fp_db_writer_new.
    unsafe { (*writer).flush(store) };
    // SAFETY: as above.
    unsafe { olaf_fp_db_writer_discard(writer) };
}

/// Frees the writer without writing what is buffered.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_db_writer_discard(writer: *mut OlafFpDbWriter) {
    // SAFETY: the caller passes a writer from olaf_fp_db_writer_new.
    drop(unsafe { Box::from_raw(writer) });
}
