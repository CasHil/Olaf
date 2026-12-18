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

//! LMDB-backed fingerprint index (`olaf_db.c`, `olaf_db_id.c`).
//!
//! The index uses the LMDB 1.0.4 sources vendored in `src/vendored/lmdb`,
//! compiled by `build.rs`, so the Rust and C versions share database files.
//! Three named databases live in one environment:
//!
//! * `olaf_fingerprints`: fingerprint hash -> `(t1 << 32) | recording id`,
//!   integer keys with sorted fixed-size duplicates;
//! * `olaf_resource_map`: recording id -> [`Metadata`] (528 bytes, C layout);
//! * `olaf_profile`: the extraction profile marker.

use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr;

use crate::cfmt::fx;
use crate::cprint;
use crate::out;

#[allow(non_camel_case_types)]
mod ffi {
    use std::ffi::{c_char, c_int, c_uint, c_void};

    pub type MDB_dbi = c_uint;
    #[repr(C)]
    pub struct MDB_env {
        _p: [u8; 0],
    }
    #[repr(C)]
    pub struct MDB_txn {
        _p: [u8; 0],
    }
    #[repr(C)]
    pub struct MDB_cursor {
        _p: [u8; 0],
    }
    #[repr(C)]
    pub struct MDB_val {
        pub mv_size: usize,
        pub mv_data: *mut c_void,
    }
    #[repr(C)]
    #[derive(Default)]
    pub struct MDB_stat {
        pub ms_psize: c_uint,
        pub ms_depth: c_uint,
        pub ms_branch_pages: usize,
        pub ms_leaf_pages: usize,
        pub ms_overflow_pages: usize,
        pub ms_entries: usize,
    }

    pub const MDB_RDONLY: c_uint = 0x20000;
    pub const MDB_NOTLS: c_uint = 0x200000;
    pub const MDB_DUPSORT: c_uint = 0x04;
    pub const MDB_INTEGERKEY: c_uint = 0x08;
    pub const MDB_DUPFIXED: c_uint = 0x10;
    pub const MDB_INTEGERDUP: c_uint = 0x20;
    pub const MDB_CREATE: c_uint = 0x40000;
    pub const MDB_NOTFOUND: c_int = -30798;
    pub const MDB_CORRUPTED: c_int = -30796;
    pub const MDB_VERSION_MISMATCH: c_int = -30794;
    pub const MDB_INVALID: c_int = -30793;

    pub const MDB_FIRST: c_int = 0;
    pub const MDB_NEXT: c_int = 8;
    pub const MDB_NEXT_DUP: c_int = 9;
    pub const MDB_SET_RANGE: c_int = 17;

    extern "C" {
        pub fn mdb_strerror(err: c_int) -> *const c_char;
        pub fn mdb_env_create(env: *mut *mut MDB_env) -> c_int;
        pub fn mdb_env_set_maxreaders(env: *mut MDB_env, readers: c_uint) -> c_int;
        pub fn mdb_env_set_mapsize(env: *mut MDB_env, size: usize) -> c_int;
        pub fn mdb_env_set_maxdbs(env: *mut MDB_env, dbs: MDB_dbi) -> c_int;
        pub fn mdb_env_open(
            env: *mut MDB_env,
            path: *const c_char,
            flags: c_uint,
            mode: u32,
        ) -> c_int;
        pub fn mdb_env_close(env: *mut MDB_env);
        pub fn mdb_txn_begin(
            env: *mut MDB_env,
            parent: *mut MDB_txn,
            flags: c_uint,
            txn: *mut *mut MDB_txn,
        ) -> c_int;
        pub fn mdb_txn_commit(txn: *mut MDB_txn) -> c_int;
        pub fn mdb_txn_abort(txn: *mut MDB_txn);
        pub fn mdb_dbi_open(
            txn: *mut MDB_txn,
            name: *const c_char,
            flags: c_uint,
            dbi: *mut MDB_dbi,
        ) -> c_int;
        pub fn mdb_stat(txn: *mut MDB_txn, dbi: MDB_dbi, stat: *mut MDB_stat) -> c_int;
        pub fn mdb_get(
            txn: *mut MDB_txn,
            dbi: MDB_dbi,
            key: *mut MDB_val,
            data: *mut MDB_val,
        ) -> c_int;
        pub fn mdb_put(
            txn: *mut MDB_txn,
            dbi: MDB_dbi,
            key: *mut MDB_val,
            data: *mut MDB_val,
            flags: c_uint,
        ) -> c_int;
        pub fn mdb_del(
            txn: *mut MDB_txn,
            dbi: MDB_dbi,
            key: *mut MDB_val,
            data: *mut MDB_val,
        ) -> c_int;
        pub fn mdb_cursor_open(
            txn: *mut MDB_txn,
            dbi: MDB_dbi,
            cursor: *mut *mut MDB_cursor,
        ) -> c_int;
        pub fn mdb_cursor_close(cursor: *mut MDB_cursor);
        pub fn mdb_cursor_get(
            cursor: *mut MDB_cursor,
            key: *mut MDB_val,
            data: *mut MDB_val,
            op: c_int,
        ) -> c_int;
    }
}

use ffi::*;

/// Size of the stored metadata row: `float duration`, padding, `long
/// fingerprints` and `char path[512]`, as laid out by a 64-bit C compiler.
pub const METADATA_BYTES: usize = 528;
const PATH_BYTES: usize = 512;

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

    fn to_bytes(&self) -> [u8; METADATA_BYTES] {
        let mut b = [0u8; METADATA_BYTES];
        b[0..4].copy_from_slice(&self.duration.to_ne_bytes());
        b[8..16].copy_from_slice(&self.fingerprints.to_ne_bytes());
        let n = self.path.len().min(PATH_BYTES - 1);
        b[16..16 + n].copy_from_slice(&self.path[..n]);
        b
    }

    fn from_bytes(b: &[u8]) -> Metadata {
        let duration = f32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
        let mut fp = [0u8; 8];
        fp.copy_from_slice(&b[8..16]);
        let path = &b[16..16 + PATH_BYTES - 1];
        let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        Metadata {
            duration,
            fingerprints: i64::from_ne_bytes(fp),
            path: path[..end].to_vec(),
        }
    }

    /// The path as text, for printing. Bytes are written as they are.
    pub fn path_lossy(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.path)
    }
}

fn strerror(code: c_int) -> String {
    // SAFETY: mdb_strerror returns a static or thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(mdb_strerror(code)) }
        .to_string_lossy()
        .into_owned()
}

/// Prints a database error and exits with status -42, like `e_ctx`.
fn fail(code: c_int, operation: &str, folder: Option<&str>) -> ! {
    eprintln!("Database Error in '{operation}': {}", strerror(code));
    if let Some(folder) = folder {
        eprintln!("  Database folder: '{folder}'");
        if code == MDB_VERSION_MISMATCH || code == MDB_INVALID {
            eprintln!("  Olaf 3.4 requires LMDB 1.0. Back up older databases and reindex in a new folder or migrate with mdb_dump and mdb_load.");
        } else {
            eprintln!("  Hint: Ensure the folder exists and is writable (mkdir -p {folder})");
        }
    }
    out::exit(-42)
}

fn check(code: c_int) {
    if code != 0 {
        fail(code, "database operation", None);
    }
}

fn val<T>(v: &T) -> MDB_val {
    MDB_val {
        mv_size: std::mem::size_of::<T>(),
        mv_data: v as *const T as *mut c_void,
    }
}

fn read_u64(v: &MDB_val) -> u64 {
    // SAFETY: callers pass values LMDB returned for 8-byte keys or data items.
    unsafe { ptr::read_unaligned(v.mv_data as *const u64) }
}

/// An open index with one transaction, read-only for queries.
pub struct Db {
    env: *mut MDB_env,
    txn: *mut MDB_txn,
    dbi_fps: MDB_dbi,
    dbi_resource_map: MDB_dbi,
    readonly: bool,
    warning_given: bool,
    path: String,
    /// False for read views, which share another handle's environment.
    owns_env: bool,
}

/// An index environment that worker threads can open read views on.
#[derive(Clone, Copy)]
pub struct SharedEnv {
    env: *mut MDB_env,
    dbi_fps: MDB_dbi,
    dbi_resource_map: MDB_dbi,
}

// SAFETY: an LMDB environment handle may be used from any thread, and the
// environment is opened with MDB_NOTLS, so each thread can hold its own read
// transaction. The owning `Db` outlives every view (scoped threads).
unsafe impl Send for SharedEnv {}
// SAFETY: as for Send: the handle is only read, and every thread opens its own
// read transaction on it.
unsafe impl Sync for SharedEnv {}

impl SharedEnv {
    /// A read-only handle with its own read transaction on the shared
    /// environment. Dropping it ends the transaction but keeps the
    /// environment open.
    pub fn read_view(&self) -> Db {
        let mut txn = ptr::null_mut();
        // SAFETY: env is open for the lifetime of the owning Db.
        let status = unsafe { mdb_txn_begin(self.env, ptr::null_mut(), MDB_RDONLY, &mut txn) };
        if status != 0 {
            fail(status, "mdb_txn_begin", None);
        }
        Db {
            env: self.env,
            txn,
            dbi_fps: self.dbi_fps,
            dbi_resource_map: self.dbi_resource_map,
            readonly: true,
            warning_given: false,
            path: String::new(),
            owns_env: false,
        }
    }
}

fn os_error(e: &std::io::Error) -> c_int {
    e.raw_os_error().unwrap_or(libc::EIO)
}

impl Db {
    /// Opens the index in `folder`. A read-only open requires an existing
    /// `data.mdb`; any failure prints the C diagnostics and exits.
    pub fn new(folder: &str, readonly: bool) -> Db {
        let path = match std::fs::canonicalize(folder) {
            Ok(p) => p,
            Err(e) => fail(os_error(&e), "database directory", Some(folder)),
        };
        match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => fail(libc::ENOTDIR, "database directory", Some(folder)),
            Err(e) => fail(os_error(&e), "database directory", Some(folder)),
        }
        let path = path.to_string_lossy().into_owned();
        let mut db = Db {
            env: ptr::null_mut(),
            txn: ptr::null_mut(),
            dbi_fps: 0,
            dbi_resource_map: 0,
            readonly,
            warning_given: false,
            path,
            owns_env: true,
        };
        let status = db.open(readonly);
        if status != 0 {
            if !db.env.is_null() {
                // SAFETY: the environment was created by open and is unused.
                unsafe { mdb_env_close(db.env) };
                db.env = ptr::null_mut();
            }
            fail(status, "environment/transaction open", Some(folder));
        }
        db
    }

    fn open(&mut self, readonly: bool) -> c_int {
        if readonly {
            if let Err(e) = std::fs::metadata(format!("{}/data.mdb", self.path)) {
                return os_error(&e);
            }
        }
        let cpath = match CString::new(self.path.as_bytes()) {
            Ok(c) => c,
            Err(_) => return libc::EINVAL,
        };
        // SAFETY: plain LMDB calls with valid pointers; errors are returned.
        unsafe {
            let mut status = mdb_env_create(&mut self.env);
            if status != 0 {
                return status;
            }
            status = mdb_env_set_maxreaders(self.env, 1024);
            if status != 0 {
                return status;
            }
            status = mdb_env_set_mapsize(self.env, 1024 * 1024 * 1024 * 1024);
            if status != 0 {
                return status;
            }
            status = mdb_env_set_maxdbs(self.env, 3);
            if status != 0 {
                return status;
            }
            status = mdb_env_open(self.env, cpath.as_ptr(), MDB_NOTLS, 0o664);
            if status != 0 {
                return status;
            }
            let mut txn = ptr::null_mut();
            status = mdb_txn_begin(
                self.env,
                ptr::null_mut(),
                if readonly { MDB_RDONLY } else { 0 },
                &mut txn,
            );
            let create = if readonly { 0 } else { MDB_CREATE };
            if status == 0 {
                status = mdb_dbi_open(
                    txn,
                    c"olaf_fingerprints".as_ptr(),
                    MDB_INTEGERKEY | MDB_DUPSORT | MDB_DUPFIXED | MDB_INTEGERDUP | create,
                    &mut self.dbi_fps,
                );
            }
            if status == 0 {
                status = mdb_dbi_open(
                    txn,
                    c"olaf_resource_map".as_ptr(),
                    MDB_INTEGERKEY | create,
                    &mut self.dbi_resource_map,
                );
            }
            if status == 0 {
                let mut profile: MDB_dbi = 0;
                status = mdb_dbi_open(txn, c"olaf_profile".as_ptr(), create, &mut profile);
                if readonly && status == MDB_NOTFOUND {
                    status = 0;
                }
            }
            // Commit even the initial read transaction: this publishes DBI handles.
            if status == 0 {
                status = mdb_txn_commit(txn);
            } else if !txn.is_null() {
                mdb_txn_abort(txn);
            }
            if status != 0 {
                return status;
            }
            mdb_txn_begin(
                self.env,
                ptr::null_mut(),
                if readonly { MDB_RDONLY } else { 0 },
                &mut self.txn,
            )
        }
    }

    /// Adds fingerprint postings. Errors are ignored, as in C.
    pub fn store(&mut self, keys: &[u64], values: &[u64]) {
        for (k, v) in keys.iter().zip(values) {
            let (mut key, mut value) = (val(k), val(v));
            // SAFETY: key and value point to live u64s for the call.
            unsafe { mdb_put(self.txn, self.dbi_fps, &mut key, &mut value, 0) };
        }
    }

    /// Removes fingerprint postings. Missing postings are ignored.
    pub fn delete(&mut self, keys: &[u64], values: &[u64]) {
        for (k, v) in keys.iter().zip(values) {
            let (mut key, mut value) = (val(k), val(v));
            // SAFETY: key and value point to live u64s for the call.
            unsafe { mdb_del(self.txn, self.dbi_fps, &mut key, &mut value) };
        }
    }

    /// Stores or replaces the metadata row of recording `id`.
    pub fn store_meta_data(&mut self, id: u32, meta: &Metadata) {
        let bytes = meta.to_bytes();
        let mut key = val(&id);
        let mut value = MDB_val {
            mv_size: METADATA_BYTES,
            mv_data: bytes.as_ptr() as *mut c_void,
        };
        // SAFETY: key and value point to live buffers for the call.
        check(unsafe { mdb_put(self.txn, self.dbi_resource_map, &mut key, &mut value, 0) });
    }

    /// Removes the metadata row of recording `id`; a missing row is fatal.
    pub fn delete_meta_data(&mut self, id: u32) {
        let mut key = val(&id);
        // SAFETY: key points to a live u32; the data is ignored for this table.
        check(unsafe { mdb_del(self.txn, self.dbi_resource_map, &mut key, ptr::null_mut()) });
    }

    /// The metadata row of recording `id`. A missing row prints a notice to
    /// standard output and yields `None`.
    pub fn find_meta_data(&mut self, id: u32) -> Option<Metadata> {
        let mut key = val(&id);
        let mut value = MDB_val {
            mv_size: 0,
            mv_data: ptr::null_mut(),
        };
        // SAFETY: LMDB fills value with a pointer into the map.
        let rc = unsafe { mdb_get(self.txn, self.dbi_resource_map, &mut key, &mut value) };
        if rc == 0 && value.mv_size >= METADATA_BYTES {
            // SAFETY: the row has METADATA_BYTES bytes.
            let bytes =
                unsafe { std::slice::from_raw_parts(value.mv_data as *const u8, METADATA_BYTES) };
            return Some(Metadata::from_bytes(bytes));
        }
        if rc == MDB_NOTFOUND {
            cprint!("No meta data with key {} \n", id);
        }
        None
    }

    /// Whether recording `id` has a metadata row.
    pub fn has_meta_data(&mut self, id: u32) -> bool {
        let mut key = val(&id);
        let mut value = MDB_val {
            mv_size: 0,
            mv_data: ptr::null_mut(),
        };
        // SAFETY: LMDB fills value with a pointer into the map.
        unsafe { mdb_get(self.txn, self.dbi_resource_map, &mut key, &mut value) == 0 }
    }

    /// Collects the posting values for keys in `start..=stop`, skipping zero
    /// values, into `results`. Returns how many were written.
    pub fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        let mut cursor = ptr::null_mut();
        // SAFETY: plain LMDB cursor calls on this handle's transaction.
        unsafe {
            check(mdb_cursor_open(self.txn, self.dbi_fps, &mut cursor));
            let start_key = start;
            let zero = 0u64;
            let mut key = val(&start_key);
            let mut value = val(&zero);
            let mut index = 0;
            let mut rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_SET_RANGE);
            loop {
                let k = read_u64(&key);
                let v = read_u64(&value);
                if k > stop {
                    break;
                }
                if index >= results.len() {
                    if !self.warning_given {
                        self.warning_given = true;
                        crate::ceprintln!("Warning: Results full, expected less than {} hash collisions, configure config->maxDBCollisions to a higher number for larger indexex ", results.len());
                    }
                    break;
                }
                if v != 0 {
                    results[index] = v;
                    index += 1;
                }
                rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT_DUP);
                if rc == MDB_NOTFOUND {
                    rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT);
                }
                if rc != 0 {
                    break;
                }
            }
            let _ = rc;
            mdb_cursor_close(cursor);
            index
        }
    }

    fn walk_metadata(&mut self, mut visit: impl FnMut(u32, &Metadata)) -> c_int {
        let mut cursor = ptr::null_mut();
        // SAFETY: plain LMDB cursor calls on this handle's transaction.
        unsafe {
            let mut rc = mdb_cursor_open(self.txn, self.dbi_resource_map, &mut cursor);
            if rc != 0 {
                return rc;
            }
            let mut key = MDB_val {
                mv_size: 0,
                mv_data: ptr::null_mut(),
            };
            let mut value = MDB_val {
                mv_size: 0,
                mv_data: ptr::null_mut(),
            };
            rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_FIRST);
            while rc == 0 {
                if key.mv_size != 4 || value.mv_size != METADATA_BYTES {
                    rc = MDB_CORRUPTED;
                    break;
                }
                let id = ptr::read_unaligned(key.mv_data as *const u32);
                let bytes = std::slice::from_raw_parts(value.mv_data as *const u8, METADATA_BYTES);
                visit(id, &Metadata::from_bytes(bytes));
                rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT);
            }
            mdb_cursor_close(cursor);
            if rc == MDB_NOTFOUND {
                0
            } else {
                rc
            }
        }
    }

    fn file_bytes(&self) -> Option<u64> {
        std::fs::metadata(format!("{}/data.mdb", self.path))
            .ok()
            .map(|m| m.len())
    }

    fn print_meta_data_stats(&mut self, verbose: bool) {
        let (mut songs, mut duration, mut fingerprints) = (0u32, 0f32, 0i64);
        let rc = self.walk_metadata(|id, row| {
            if verbose {
                if songs == 0 {
                    cprint!("  key  \tduration(s)\tPrints(#)\tPrints(#/s)\tpath\n");
                }
                let rate = if row.duration > 0.0 {
                    row.fingerprints as f32 / row.duration
                } else {
                    0.0
                };
                cprint!(
                    "{:>12}\t{}s\t{:>6}fps\t{}fps/s\t'",
                    id,
                    fx(row.duration, 3),
                    row.fingerprints,
                    fx(rate, 3)
                );
                out::write_bytes(&row.path);
                cprint!("'\n");
            }
            duration += row.duration;
            fingerprints += row.fingerprints;
            songs += 1;
        });
        check(rc);
        if songs == 0 {
            cprint!("Number of songs (#):\t{}\n", 0);
            cprint!("Total duration (s):\t{}\n", fx(0.0, 3));
            cprint!("Avg prints/s (fp/s):\t{}\n", fx(0.0, 3));
            return;
        }
        let per_second = fingerprints as f32 / duration;
        cprint!("Number of songs (#):\t{}\n", songs);
        cprint!("Total duration (s):\t{}\n", fx(duration, 3));
        cprint!("Avg prints/s (fp/s):\t{}\n", fx(per_second, 3));
        cprint!("\n");
    }

    /// Prints LMDB statistics and the indexed recordings (`olaf_db_stats`).
    pub fn stats(&mut self) {
        let mut stats = MDB_stat::default();
        // SAFETY: stat is a valid out pointer.
        let err = unsafe { mdb_stat(self.txn, self.dbi_fps, &mut stats) };
        if err != 0 {
            eprintln!("Can't retrieve the database statistics: {}", strerror(err));
            return;
        }
        cprint!("[MDB database statistics]\n");
        cprint!("=========================\n");
        cprint!("> Size of database page:        {}\n", stats.ms_psize);
        cprint!("> Depth of the B-tree:          {}\n", stats.ms_depth);
        cprint!(
            "> Number of items in databases: {}\n",
            stats.ms_entries as c_int
        );
        let bytes = self.file_bytes().unwrap_or(0);
        cprint!(
            "> File size of the databases:   {}MB\n",
            bytes / (1024 * 1024)
        );
        cprint!("=========================\n\n");
        self.print_meta_data_stats(true);
    }

    /// Commits (or, read-only, ends) the transaction and closes the index.
    /// The environment, for read views on other threads (see
    /// [`SharedEnv::read_view`]). Only for read-only handles.
    pub fn share(&self) -> SharedEnv {
        assert!(self.readonly && self.owns_env);
        SharedEnv {
            env: self.env,
            dbi_fps: self.dbi_fps,
            dbi_resource_map: self.dbi_resource_map,
        }
    }

    pub fn destroy(self) {
        self.finish(true)
    }

    /// Discards changes and closes the index.
    pub fn abort(self) {
        self.finish(false)
    }

    fn finish(mut self, commit: bool) {
        let mut status = 0;
        // SAFETY: the transaction and environment are owned by this handle.
        unsafe {
            if !commit || self.readonly {
                mdb_txn_abort(self.txn);
            } else {
                status = mdb_txn_commit(self.txn);
            }
            self.txn = ptr::null_mut();
            if status != 0 {
                eprintln!("Database commit failed for '{}'", self.path);
            }
            mdb_env_close(self.env);
            self.env = ptr::null_mut();
        }
        if status != 0 {
            fail(status, "mdb_txn_commit", None);
        }
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        // SAFETY: only reached for handles that were not finished explicitly.
        unsafe {
            if !self.txn.is_null() {
                mdb_txn_abort(self.txn);
            }
            if !self.env.is_null() && self.owns_env {
                mdb_env_close(self.env);
            }
        }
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

#[allow(dead_code)]
fn _assert_types(_: c_char, _: c_uint) {}
