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

//! In-memory index for embedded and browser builds (`olaf_db_mem.c`,
//! `olaf_fp_db_writer_mem.c`, `olaf_db_mem_pack.h`).
//!
//! The index is one reference recording whose fingerprints are compiled into
//! the program. `olaf_mem store` prints them as a C header (the format of
//! `src/olaf_fp_ref_mem.h`); `build.rs` turns that header into [`reference`],
//! so C and Rust builds compile in the same data.
//!
//! Each fingerprint is packed into one `u64`: the 48-bit hash in the upper
//! bits and the 16-bit anchor hop in the lower bits. The array is sorted.

use alloc::vec::Vec;
use core::fmt::{self, Write};

use crate::cfmt::fx;
use crate::fp_extractor::{hash, Fingerprint};
use crate::index::Index;
use crate::meta::Metadata;

#[allow(clippy::unreadable_literal, reason = "generated from the C header")]
mod compiled {
    include!(concat!(env!("OUT_DIR"), "/olaf_fp_ref_mem.rs"));
}

/// Packs a 48-bit hash and a 16-bit hop index (`olaf_db_mem_try_pack`).
#[must_use]
pub fn try_pack(hash: u64, t: u32) -> Option<u64> {
    if hash > (u64::MAX >> 16) || t > u32::from(u16::MAX) {
        return None;
    }
    Some((hash << 16) + u64::from(t))
}

/// Splits a packed record into hash and hop (`olaf_db_mem_unpack`).
#[must_use]
#[expect(clippy::cast_possible_truncation, reason = "C keeps the low bits")]
pub fn unpack(packed: u64) -> (u64, u32) {
    (packed >> 16, u32::from(packed as u16))
}

/// A reference recording: what a reference header defines.
#[derive(Clone, Copy, Debug)]
pub struct Reference<'a> {
    /// Packed fingerprints, sorted (`olaf_db_mem_fps`).
    pub fps: &'a [u64],
    /// `olaf_db_mem_audio_id`.
    pub audio_id: u32,
    /// `olaf_db_mem_audio_path`.
    pub audio_path: &'a [u8],
    /// `olaf_db_mem_audio_duration`.
    pub audio_duration: f64,
}

/// The reference compiled into this build (by default from
/// `src/olaf_fp_ref_mem.h`; see `build.rs`).
#[must_use]
pub fn reference() -> Reference<'static> {
    let n = compiled::LENGTH.min(compiled::FPS.len());
    Reference {
        fps: &compiled::FPS[..n],
        audio_id: compiled::AUDIO_ID,
        audio_path: compiled::AUDIO_PATH,
        audio_duration: compiled::AUDIO_DURATION,
    }
}

/// A `&[u8]` shown the way `printf("%s")` writes it. Invalid UTF-8 is
/// written as replacement characters, since `core::fmt` only carries text.
struct CStr<'a>(&'a [u8]);

impl fmt::Display for CStr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for chunk in self.0.utf8_chunks() {
            f.write_str(chunk.valid())?;
            if !chunk.invalid().is_empty() {
                f.write_char(char::REPLACEMENT_CHARACTER)?;
            }
        }
        Ok(())
    }
}

/// The in-memory index (`Olaf_DB` of `olaf_db_mem.c`).
pub struct MemDb<'a> {
    reference: Reference<'a>,
}

/// glibc's `bsearch`: the index of an element that compares equal, as
/// glibc finds it. Among equal elements the one hit first by its halving
/// is returned, which decides the order of collisions in the results.
fn bsearch(array: &[u64], key: u64) -> Option<usize> {
    let (mut l, mut u) = (0usize, array.len());
    while l < u {
        // Not `midpoint`: this is glibc's probe order, and slices are far below
        // usize::MAX / 2.
        #[allow(clippy::manual_midpoint, reason = "glibc's arithmetic")]
        let idx = (l + u) / 2;
        let (a, b) = (key >> 16, array[idx] >> 16);
        match a.cmp(&b) {
            core::cmp::Ordering::Less => u = idx,
            core::cmp::Ordering::Greater => l = idx + 1,
            core::cmp::Ordering::Equal => return Some(idx),
        }
    }
    None
}

impl<'a> MemDb<'a> {
    /// Opens the index on `reference`, printing the line `olaf_db_new` prints.
    #[must_use]
    #[expect(clippy::cast_possible_wrap, reason = "C prints the id with %d")]
    pub fn new(reference: Reference<'a>) -> MemDb<'a> {
        let (duration, n, id) = (
            fx(reference.audio_duration, 3),
            reference.fps.len(),
            reference.audio_id as i32,
        );
        #[cfg(feature = "std")]
        if core::str::from_utf8(reference.audio_path).is_err() {
            // Keep the path's bytes: a diagnostic line can only carry text.
            use std::io::Write as _;
            let mut line = b"Mem DB for '".to_vec();
            line.extend_from_slice(reference.audio_path);
            line.extend_from_slice(
                alloc::format!("', {duration}s duration, {n} fingerprints, {id} identifier\n")
                    .as_bytes(),
            );
            let _ = std::io::stderr().write_all(&line);
            return MemDb { reference };
        }
        crate::ceprintln!(
            "Mem DB for '{}', {}s duration, {} fingerprints, {} identifier",
            CStr(reference.audio_path),
            duration,
            n,
            id
        );
        MemDb { reference }
    }

    /// The reference this index searches.
    #[must_use]
    pub fn reference(&self) -> &Reference<'a> {
        &self.reference
    }

    /// Whether any fingerprint hash lies in `start..=stop`
    /// (`olaf_db_find_single`).
    #[must_use]
    pub fn find_single(&self, start: u64, stop: u64) -> bool {
        for &packed in self.reference.fps {
            let (h, _) = unpack(packed);
            if h < start {
                continue;
            }
            return h <= stop;
        }
        false
    }

    /// Writes the statistics line of `olaf_db_stats`.
    ///
    /// # Errors
    ///
    /// When `w` fails.
    pub fn write_stats(&self, w: &mut impl Write) -> fmt::Result {
        writeln!(
            w,
            "Number of fingerprints in header file: {}",
            self.reference.fps.len()
        )
    }
}

impl Index for MemDb<'_> {
    fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        let fps = self.reference.fps;
        let id = u64::from(self.reference.audio_id);
        let mut found = None;
        let mut key = start;
        while key <= stop {
            let Some(packed) = try_pack(key, 0) else {
                break;
            };
            found = bsearch(fps, packed);
            if found.is_some() || key == u64::MAX {
                break;
            }
            key += 1;
        }
        let Some(index) = found else { return 0 };
        let mut n = 0;
        let mut take = |packed: u64, n: &mut usize| -> bool {
            let (h, t) = unpack(packed);
            if h < start || h > stop {
                return false;
            }
            if *n < results.len() {
                results[*n] = (u64::from(t) << 32) + id;
                *n += 1;
            } else {
                crate::ceprintln!(
                    "Ignored result, max number of results {} reached",
                    results.len()
                );
            }
            true
        };
        // On and before the match, then after it.
        for i in (0..=index).rev() {
            if !take(fps[i], &mut n) {
                break;
            }
        }
        for &packed in &fps[index + 1..] {
            if !take(packed, &mut n) {
                break;
            }
        }
        n
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "C stores the duration as float and the count as long"
    )]
    fn find_meta_data(&mut self, id: u32) -> Option<Metadata> {
        let r = &self.reference;
        (id == r.audio_id)
            .then(|| Metadata::new(r.audio_duration as f32, r.fps.len() as i64, r.audio_path))
    }
}

/// Writes the metadata part of a reference header to `out`, as
/// `olaf_db_store_meta_data` of the memory index prints it. The path is
/// written byte for byte.
#[expect(clippy::cast_sign_loss, reason = "C prints the count with %zu")]
pub fn write_meta_data(out: &mut dyn FnMut(&[u8]), id: u32, meta: &Metadata) {
    let head = alloc::format!(
        "\n/** The length of the fingerprint array */\n\
         const size_t olaf_db_mem_fp_length      = {};\n\
         \n/** The single audio identifier: only one item can be stored in the memory store. */\n\
         const uint32_t olaf_db_mem_audio_id     = {id};\n\
         \n/** The path of the original audio file. */\n\
         const char* olaf_db_mem_audio_path      = \"",
        meta.fingerprints as u64
    );
    out(head.as_bytes());
    out(&meta.path);
    let tail = alloc::format!(
        "\";\n\
         \n/** The duration, in seconds, of the original audio file. */\n\
         const double olaf_db_mem_audio_duration = {};\n",
        fx(meta.duration, 6)
    );
    out(tail.as_bytes());
}

/// Collects the fingerprints of one recording for a reference header
/// (`Olaf_FP_DB_Writer` of `olaf_fp_db_writer_mem.c`).
pub struct MemWriter {
    hashes: Vec<u64>,
    capacity: usize,
    failed: bool,
}

impl MemWriter {
    /// A writer with room for `capacity` fingerprints (100,000 in C).
    #[must_use]
    pub fn with_capacity(capacity: usize) -> MemWriter {
        MemWriter {
            hashes: Vec::new(),
            capacity,
            failed: false,
        }
    }

    /// Adds a batch. On overflow it stops and later writes nothing.
    #[expect(
        clippy::cast_sign_loss,
        reason = "a negative hop fails try_pack, as in C"
    )]
    pub fn store(&mut self, fingerprints: &[Fingerprint]) {
        for f in fingerprints {
            if self.failed {
                break;
            }
            if self.hashes.len() == self.capacity {
                crate::ceprintln!(
                    "Memory index capacity exceeded. Refusing to emit an incomplete index."
                );
                self.failed = true;
            } else if let Some(packed) = try_pack(hash(f), f.time_index1 as u32) {
                self.hashes.push(packed);
            } else {
                crate::ceprintln!("Memory index requires a 48-bit hash and a 16-bit timestamp. Refusing to emit an invalid index.");
                self.failed = true;
            }
        }
    }

    /// Whether storing failed.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Writes the fingerprint part of a reference header, sorted, as
    /// `olaf_fp_db_writer_destroy` does. Writes nothing after a failure or
    /// without fingerprints.
    pub fn finish(mut self, out: &mut dyn FnMut(&[u8])) {
        if self.failed || self.hashes.is_empty() {
            return;
        }
        self.hashes.sort_unstable();
        out(b"/**@file olaf_fp_ref_mem.h \n");
        out(b" * @brief The in-memory 'database' of fingerprints used to match queries against in the 'memory' configuration. \n");
        out(b" */\n");
        out(b"#include <stdint.h>\n\n");
        out(b"/**The array with fingerprints.*/\n");
        out(b"const uint64_t olaf_db_mem_fps[] = {\n");
        let mut line = alloc::string::String::new();
        for h in &self.hashes {
            line.clear();
            let _ = writeln!(line, "{h},");
            out(line.as_bytes());
        }
        out(b"};\n");
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    reason = "small test data, exact expected values"
)]
mod tests {
    use super::*;

    #[test]
    fn packing_round_trips() {
        assert_eq!(try_pack(5, 7), Some((5 << 16) | 7));
        assert_eq!(try_pack(1 << 48, 0), None);
        assert_eq!(try_pack(1, 65536), None);
        assert_eq!(unpack((123 << 16) | 65535), (123, 65535));
    }

    #[test]
    fn finds_collisions_on_both_sides() {
        let fps = [
            10 << 16 | 1,
            11 << 16 | 2,
            11 << 16 | 3,
            11 << 16 | 4,
            12 << 16 | 5,
        ];
        let mut db = MemDb {
            reference: Reference {
                fps: &fps,
                audio_id: 9,
                audio_path: b"x",
                audio_duration: 1.0,
            },
        };
        let mut out = [0u64; 8];
        let n = db.find(11, 11, &mut out);
        let mut hops: Vec<u64> = out[..n].iter().map(|v| v >> 32).collect();
        hops.sort_unstable();
        assert_eq!(hops, [2, 3, 4]);
        assert!(out[..n].iter().all(|v| v & 0xFFFF_FFFF == 9));
        assert_eq!(db.find(13, 20, &mut out), 0);
        assert!(db.find_single(12, 12));
        assert!(!db.find_single(13, 14));
    }

    #[test]
    fn packing_limits() {
        let max_hash = u64::MAX >> 16;
        assert_eq!(try_pack(max_hash, 65535), Some(u64::MAX));
        assert_eq!(try_pack(max_hash + 1, 0), None);
        assert_eq!(try_pack(0, 65535), Some(65535));
        assert_eq!(try_pack(3, 65536), None);
        assert_eq!(try_pack(1, 1), Some(0x1_0001));
    }

    /// Runs `f` on a thread and fails if it takes more than ten seconds, so
    /// a search that never ends fails the test instead of hanging it.
    fn within_ten_seconds<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(f()).ok());
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("finished in time")
    }

    #[test]
    fn bsearch_probes_like_glibc() {
        let array: Vec<u64> = (0..100u64).map(|h| (h * 3) << 16).collect();
        let found = within_ten_seconds(move || {
            (0..310u64)
                .map(|k| bsearch(&array, k << 16))
                .collect::<Vec<_>>()
        });
        for (k, f) in found.iter().enumerate() {
            let want = (k % 3 == 0 && k < 300).then_some(k / 3);
            assert_eq!(*f, want, "key {k}");
        }
        // Among equal hashes glibc returns the first one its halving hits.
        let equal = [1u64 << 16, 1 << 16 | 1, 1 << 16 | 2, 1 << 16 | 3, 2 << 16];
        assert_eq!(
            within_ten_seconds(move || bsearch(&equal, 1 << 16)),
            Some(2)
        );
        assert_eq!(within_ten_seconds(|| bsearch(&[], 0)), None);
    }

    #[test]
    fn metadata_of_the_reference() {
        let fps = [1u64 << 16, 2 << 16];
        let mut db = MemDb {
            reference: Reference {
                fps: &fps,
                audio_id: 4,
                audio_path: b"song.mp3",
                audio_duration: 12.5,
            },
        };
        let meta = db.find_meta_data(4).expect("metadata");
        assert_eq!(meta.duration, 12.5);
        assert_eq!(meta.fingerprints, 2);
        assert_eq!(meta.path, b"song.mp3");
        assert!(db.find_meta_data(5).is_none());
    }

    fn fingerprint(t: i32) -> Fingerprint {
        Fingerprint {
            frequency_bin1: 10,
            time_index1: t,
            magnitude1: 1.0,
            frequency_bin2: 20,
            time_index2: t + 5,
            magnitude2: 1.0,
            frequency_bin3: 30,
            time_index3: t + 9,
            magnitude3: 1.0,
        }
    }

    fn written(writer: MemWriter) -> String {
        let mut bytes = Vec::new();
        writer.finish(&mut |b: &[u8]| bytes.extend_from_slice(b));
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn writer_refuses_overflow_and_bad_hops() {
        let mut ok = MemWriter::with_capacity(3);
        ok.store(&[fingerprint(7), fingerprint(3)]);
        assert!(!ok.failed());
        let text = written(ok);
        let packed = |t: u32| try_pack(hash(&fingerprint(t as i32)), t).unwrap();
        assert!(
            text.ends_with(&format!("{{\n{},\n{},\n}};\n", packed(3), packed(7))),
            "{text}"
        );

        let mut full = MemWriter::with_capacity(1);
        full.store(&[fingerprint(1), fingerprint(2)]);
        assert!(full.failed());
        assert_eq!(written(full), "");

        let mut negative = MemWriter::with_capacity(10);
        negative.store(&[fingerprint(-1)]);
        assert!(negative.failed());
        let mut late = MemWriter::with_capacity(10);
        late.store(&[fingerprint(65_536)]);
        assert!(late.failed());
        assert_eq!(written(MemWriter::with_capacity(10)), "");
    }

    #[test]
    fn find_stops_at_the_buffer_and_ends_on_misses() {
        static FPS: [u64; 4] = [3 << 16 | 1, 3 << 16 | 2, 3 << 16 | 3, 9 << 16];
        let reference = Reference {
            fps: &FPS,
            audio_id: 9,
            audio_path: b"x",
            audio_duration: 1.0,
        };
        let mut db = MemDb { reference };
        let mut two = [0u64; 2];
        assert_eq!(db.find(3, 3, &mut two), 2);
        let mut three = [0u64; 3];
        assert_eq!(db.find(3, 3, &mut three), 3);
        let misses = within_ten_seconds(move || {
            let mut db = MemDb { reference };
            let mut out = [0u64; 4];
            (
                db.find(0, 2, &mut out),
                db.find(4, 8, &mut out),
                db.find(0, 3, &mut out),
            )
        });
        assert_eq!(misses, (0, 0, 3));
    }
}
