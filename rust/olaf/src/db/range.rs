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

//! `olaf_db_range`: index entries with their keys, for the Gabor matcher.

use std::ptr;

use super::ffi::{
    mdb_cursor_close, mdb_cursor_get, mdb_cursor_open, MDB_NEXT, MDB_NOTFOUND, MDB_SET_RANGE,
};
use super::{val, Db};
use crate::geometry::{DbHit, RangeIndex};

impl Db {
    /// Writes the entries with keys in `lo..=hi`, in key order and with
    /// every duplicate, to `out`. Returns how many, `out.len() + 1` when
    /// there were more, or `None` on an error (`olaf_db_range`).
    pub fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize> {
        if lo > hi {
            return Some(0);
        }
        let mut cursor = ptr::null_mut();
        // SAFETY: plain LMDB cursor calls on this handle's transaction; key
        // and value point into the map or to `lo` while they are read.
        unsafe {
            if mdb_cursor_open(self.txn, self.dbi_fps, &raw mut cursor) != 0 {
                return None;
            }
            let zero = 0u64;
            let mut key = val(&lo);
            let mut value = val(&zero);
            let mut n = 0;
            let mut rc = mdb_cursor_get(cursor, &raw mut key, &raw mut value, MDB_SET_RANGE);
            while rc == 0 {
                if key.mv_size != 8 || value.mv_size != 8 {
                    mdb_cursor_close(cursor);
                    return None;
                }
                let current = (key.mv_data as *const u64).read_unaligned();
                if current > hi {
                    break;
                }
                if n == out.len() {
                    n += 1;
                    break;
                }
                out[n] = DbHit {
                    key: current,
                    value: (value.mv_data as *const u64).read_unaligned(),
                };
                n += 1;
                rc = mdb_cursor_get(cursor, &raw mut key, &raw mut value, MDB_NEXT);
            }
            mdb_cursor_close(cursor);
            (rc == 0 || rc == MDB_NOTFOUND).then_some(n)
        }
    }
}

impl RangeIndex for Db {
    fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize> {
        Db::range(self, lo, hi, out)
    }
}
