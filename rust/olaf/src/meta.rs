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

//! Recording metadata (`Olaf_Resource_Metadata`) and recording ids
//! (`olaf_db_id.c`).

use alloc::vec::Vec;

/// Bytes in the C struct's `path` field, the terminating NUL included.
pub(crate) const PATH_BYTES: usize = 512;

/// Duration, fingerprint count and path of an indexed recording
/// (`Olaf_Resource_Metadata`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    pub duration: f32,
    pub fingerprints: i64,
    /// Path bytes, without the terminating NUL, at most 511 bytes.
    pub path: Vec<u8>,
}

impl Metadata {
    /// A row with `path` cut to 511 bytes, as `snprintf` into `char[512]` does.
    #[must_use]
    pub fn new(duration: f32, fingerprints: i64, path: &[u8]) -> Metadata {
        let n = path.len().min(PATH_BYTES - 1);
        Metadata {
            duration,
            fingerprints,
            path: path[..n].to_vec(),
        }
    }

    /// The path as text, for printing. Bytes are written as they are.
    #[must_use]
    pub fn path_lossy(&self) -> alloc::borrow::Cow<'_, str> {
        alloc::string::String::from_utf8_lossy(&self.path)
    }
}

/// Jenkins one-at-a-time hash over the bytes of `key`. Bytes are added as
/// signed `char`s, as on x86 C compilers.
#[must_use]
pub fn string_hash(key: &[u8]) -> u32 {
    let mut hash: u32 = 0;
    for &b in key {
        // A signed char, sign-extended: bytes above 127 add 2^32 - 256 + b.
        hash = hash.wrapping_add(i32::from(b.cast_signed()).cast_unsigned());
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash = hash.wrapping_add(hash << 15);
    hash
}

/// The numeric id of a recording: a decimal name below 2^32 without a leading
/// zero is used as is; anything else is hashed with [`string_hash`].
#[must_use]
pub fn identifier_id(identifier: &[u8]) -> u32 {
    let len = identifier.len();
    if len == 0 || (len > 1 && identifier[0] == b'0') || len > 10 {
        return string_hash(identifier);
    }
    let mut value: u64 = 0;
    for &c in identifier {
        if !c.is_ascii_digit() {
            return string_hash(identifier);
        }
        value = value * 10 + u64::from(c - b'0');
        if value > 0xFFFF_FFFF {
            return string_hash(identifier);
        }
    }
    #[expect(clippy::cast_possible_truncation, reason = "checked above")]
    let id = value as u32;
    id
}
