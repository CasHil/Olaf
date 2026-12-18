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

//! Fingerprint sinks: the buffered index writer (`olaf_fp_db_writer.c`), the
//! CSV printer (`olaf_fp_file_writer.c`) and the CSV cache importer
//! (`olaf_fp_db_writer_cache.c`).

use std::fs::File;
use std::io::{BufRead, BufReader};

use crate::cfmt::fx;
use crate::config::Config;
use crate::cprint;
#[cfg(feature = "lmdb")]
use crate::db::Db;
use crate::fp_extractor::{hash, Fingerprint};
use crate::index::Store;
use crate::meta::Metadata;

#[cfg(feature = "lmdb")]
const CAPACITY: usize = 1 << 12;

/// Index value of a fingerprint of recording `id`: first time index in the
/// upper half, recording id in the lower half.
fn posting(id: u32, f: &Fingerprint) -> u64 {
    let t1 = f.time_index1 as i64 as u64;
    (t1 << 32).wrapping_add(id as u64)
}

/// Appends the index keys and values of `fingerprints` of recording `id`.
pub fn postings(id: u32, fingerprints: &[Fingerprint], keys: &mut Vec<u64>, values: &mut Vec<u64>) {
    for f in fingerprints {
        keys.push(hash(f));
        values.push(posting(id, f));
    }
}

/// Buffers postings for one recording and writes them in blocks of 4096.
#[cfg(feature = "lmdb")]
pub struct DbWriter {
    keys: Vec<u64>,
    values: Vec<u64>,
    id: u32,
}

#[cfg(feature = "lmdb")]
impl DbWriter {
    /// A writer for recording `id`.
    pub fn new(id: u32) -> DbWriter {
        DbWriter {
            keys: Vec::with_capacity(CAPACITY),
            values: Vec::with_capacity(CAPACITY),
            id,
        }
    }

    fn flush(&mut self, db: &mut Db, store: bool) {
        if self.keys.is_empty() {
            return;
        }
        if store {
            db.store(&self.keys, &self.values);
        } else {
            db.delete(&self.keys, &self.values);
        }
        self.keys.clear();
        self.values.clear();
    }

    /// Adds a batch, storing or deleting full blocks as they fill.
    pub fn append(&mut self, db: &mut Db, fingerprints: &[Fingerprint], store: bool) {
        for f in fingerprints {
            if self.keys.len() == CAPACITY {
                self.flush(db, store);
            }
            self.keys.push(hash(f));
            self.values.push(posting(self.id, f));
        }
    }

    /// Writes what is left.
    pub fn finish(mut self, db: &mut Db, store: bool) {
        self.flush(db, store);
    }
}

/// Prints the CSV header of `print` mode.
pub fn write_header() {
    cprint!("fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3\n");
}

/// Prints one CSV line per fingerprint.
pub fn write_fingerprints(fingerprints: &[Fingerprint]) {
    for f in fingerprints {
        cprint!(
            "{}, {}, {}, {}, {}, {}, {}, {}, {}, {}\n",
            hash(f),
            f.time_index1,
            f.frequency_bin1,
            fx(f.magnitude1, 6),
            f.time_index2,
            f.frequency_bin2,
            fx(f.magnitude2, 6),
            f.time_index3,
            f.frequency_bin3,
            fx(f.magnitude3, 6)
        );
    }
}

/// Writes the CSV header of print and cache mode to `w`
/// (`olaf_fp_file_writer_write_header`).
///
/// # Errors
/// When writing to `w` fails.
pub fn write_header_to(w: &mut dyn std::io::Write) -> std::io::Result<()> {
    w.write_all(b"fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3\n")
}

/// Writes one CSV line per fingerprint to `w` (`olaf_fp_file_writer_write`).
///
/// # Errors
/// When writing to `w` fails.
pub fn write_fingerprints_to(
    w: &mut dyn std::io::Write,
    fingerprints: &[Fingerprint],
) -> std::io::Result<()> {
    for f in fingerprints {
        writeln!(
            w,
            "{}, {}, {}, {}, {}, {}, {}, {}, {}, {}",
            hash(f),
            f.time_index1,
            f.frequency_bin1,
            fx(f.magnitude1, 6),
            f.time_index2,
            f.frequency_bin2,
            fx(f.magnitude2, 6),
            f.time_index3,
            f.frequency_bin3,
            fx(f.magnitude3, 6)
        )?;
    }
    Ok(())
}

/// Writes the metadata lines of a cache entry (`olaf_fp_file_writer_destroy`).
///
/// # Errors
/// When writing to `w` fails.
pub fn write_meta_to(w: &mut dyn std::io::Write, meta: &Metadata) -> std::io::Result<()> {
    w.write_all(b"path=")?;
    w.write_all(&meta.path)?;
    write!(
        w,
        "\nduration={}\nfingerprints={}\n",
        fx(meta.duration, 3),
        meta.fingerprints
    )
}

/// `strtoull(text, NULL, 10)`: leading white space, an optional sign and
/// decimal digits; saturates at `u64::MAX` and wraps a negative value.
fn strtoull(text: &[u8]) -> u64 {
    let mut i = 0;
    while i < text.len() && matches!(text[i], b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r') {
        i += 1;
    }
    let mut negative = false;
    if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
        negative = text[i] == b'-';
        i += 1;
    }
    let mut value: u64 = 0;
    let mut overflow = false;
    while i < text.len() && text[i].is_ascii_digit() {
        match value
            .checked_mul(10)
            .and_then(|v| v.checked_add((text[i] - b'0') as u64))
        {
            Some(v) => value = v,
            None => overflow = true,
        }
        i += 1;
    }
    if overflow {
        return u64::MAX;
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

const FP_ARRAY_SIZE: usize = 10000;
const MAX_LINE_LEN: usize = 2048;

/// Reads one `fgets` chunk: up to `MAX_LINE_LEN - 1` bytes, ending after a
/// newline when there is one.
fn fgets(reader: &mut impl BufRead, line: &mut Vec<u8>) -> bool {
    line.clear();
    while line.len() < MAX_LINE_LEN - 1 {
        let buf = match reader.fill_buf() {
            Ok(b) => b,
            Err(_) => break,
        };
        if buf.is_empty() {
            break;
        }
        let room = MAX_LINE_LEN - 1 - line.len();
        let take = buf
            .iter()
            .take(room)
            .position(|&b| b == b'\n')
            .map(|p| p + 1)
            .unwrap_or(buf.len().min(room));
        line.extend_from_slice(&buf[..take]);
        reader.consume(take);
        if line.last() == Some(&b'\n') {
            break;
        }
    }
    !line.is_empty()
}

/// Stores the fingerprints of a CSV cache under recording id 0 with the path
/// `(null)`, as `olaf_c store_cached` does: the C command never sets the
/// recording, so every cache lands under that one id. Every line, the header
/// included, counts as a fingerprint.
pub fn store_cached(db: &mut impl Store, config: &Config, csv_filename: &str) {
    let id: u64 = 0;
    let mut hashes = Vec::with_capacity(FP_ARRAY_SIZE);
    let mut values = Vec::with_capacity(FP_ARRAY_SIZE);
    let mut counter: i64 = 0;
    let mut last_t1: u64 = 0;
    let mut previous_value: u64 = 0;
    match File::open(csv_filename) {
        Err(_) => eprintln!("Failed to open file: {csv_filename}"),
        Ok(file) => {
            let mut reader = BufReader::new(file);
            let mut line = Vec::new();
            while fgets(&mut reader, &mut line) {
                let mut hash_value = 0;
                let mut value = previous_value;
                let tokens = line.split(|&b| b == b',').filter(|t| !t.is_empty());
                for (column, token) in tokens.take(2).enumerate() {
                    if column == 0 {
                        hash_value = strtoull(token);
                    } else {
                        let t = strtoull(token);
                        last_t1 = t;
                        value = (t << 32).wrapping_add(id);
                    }
                }
                previous_value = value;
                hashes.push(hash_value);
                values.push(value);
                counter += 1;
                if hashes.len() == FP_ARRAY_SIZE {
                    db.store(&hashes, &values);
                    hashes.clear();
                    values.clear();
                }
            }
            db.store(&hashes, &values);
        }
    }
    let seconds_per_block = config.audio_step_size as f32 / config.audio_sample_rate as f32;
    let duration = last_t1 as f32 * seconds_per_block;
    db.store_meta_data(id as u32, &Metadata::new(duration, counter, b"(null)"));
}
