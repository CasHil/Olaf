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
    pub fn new(duration: f32, fingerprints: i64, path: &[u8]) -> Metadata {
        let n = path.len().min(PATH_BYTES - 1);
        Metadata {
            duration,
            fingerprints,
            path: path[..n].to_vec(),
        }
    }

    /// The path as text, for printing. Bytes are written as they are.
    pub fn path_lossy(&self) -> alloc::borrow::Cow<'_, str> {
        alloc::string::String::from_utf8_lossy(&self.path)
    }
}

/// Jenkins one-at-a-time hash over the bytes of `key`. Bytes are added as
/// signed `char`s, as on x86 C compilers.
pub fn string_hash(key: &[u8]) -> u32 {
    let mut hash: u32 = 0;
    for &b in key {
        hash = hash.wrapping_add(b as i8 as i32 as u32);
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
        value = value * 10 + (c - b'0') as u64;
        if value > 0xFFFF_FFFF {
            return string_hash(identifier);
        }
    }
    value as u32
}
