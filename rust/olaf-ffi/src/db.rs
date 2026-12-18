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

//! `olaf_db.h`: the LMDB index, ported from `olaf_db.c` in full.
//!
//! Handles on the same folder share one LMDB environment (LMDB allows one per
//! process), registered by the folder's device and inode. One writer at a
//! time holds an environment's writer lock, from `olaf_db_new` to
//! `olaf_db_destroy`. Errors that C reports with `e_ctx` print the same text
//! and exit with status -42.

use std::ffi::{c_char, c_int, c_long, c_void, CStr};
use std::ptr;

use olaf_core::index::Index;
use olaf_core::meta::Metadata;

use crate::cio::c_bytes;
use crate::{eprintf, printf};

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
    pub const MDB_NOTLS: c_uint = 0x20_0000;
    pub const MDB_NOOVERWRITE: c_uint = 0x10;
    pub const MDB_DUPSORT: c_uint = 0x04;
    pub const MDB_INTEGERKEY: c_uint = 0x08;
    pub const MDB_DUPFIXED: c_uint = 0x10;
    pub const MDB_INTEGERDUP: c_uint = 0x20;
    pub const MDB_CREATE: c_uint = 0x4_0000;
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
            mode: libc::mode_t,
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

/// `Olaf_Resource_Metadata`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct OlafResourceMetadata {
    pub duration: f32,
    pub fingerprints: c_long,
    pub path: [c_char; 512],
}

impl OlafResourceMetadata {
    fn path_bytes(&self) -> &[u8] {
        // SAFETY: c_char and u8 have the same size; the slice stays in the array.
        let bytes = unsafe { std::slice::from_raw_parts(self.path.as_ptr().cast::<u8>(), 512) };
        let n = bytes.iter().position(|&b| b == 0).unwrap_or(512);
        &bytes[..n]
    }

    /// `snprintf(path, 512, "%s", src)`.
    fn set_path(&mut self, src: &[u8]) {
        let n = src.len().min(511);
        for (d, &s) in self.path.iter_mut().zip(&src[..n]) {
            *d = s as c_char;
        }
        self.path[n] = 0;
    }

    fn zeroed() -> OlafResourceMetadata {
        OlafResourceMetadata {
            duration: 0.0,
            fingerprints: 0,
            path: [0; 512],
        }
    }
}

/// `struct Olaf_DB_Hit`.
#[repr(C)]
pub struct OlafDbHit {
    pub key: u64,
    pub value: u64,
}

/// `Olaf_DB_Storage`.
#[repr(C)]
pub struct OlafDbStorage {
    pub file_bytes: u64,
    pub entries: u64,
    pub page_size: u32,
    pub depth: u32,
}

/// `Olaf_DB_Stats`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OlafDbStats {
    pub song_count: u32,
    pub total_duration: f32,
    pub total_fingerprints: c_long,
}

/// `Olaf_DB_Visitor`.
pub type OlafDbVisitor =
    Option<unsafe extern "C" fn(*mut c_void, u32, *const OlafResourceMetadata) -> bool>;

/// A pthread mutex at a fixed address, for locks held across calls.
struct Lock(Box<std::cell::UnsafeCell<libc::pthread_mutex_t>>);

impl Lock {
    fn new() -> Lock {
        Lock(Box::new(std::cell::UnsafeCell::new(
            libc::PTHREAD_MUTEX_INITIALIZER,
        )))
    }
    fn lock(&self) {
        // SAFETY: the mutex is initialised and never moves.
        unsafe { libc::pthread_mutex_lock(self.0.get()) };
    }
    fn unlock(&self) {
        // SAFETY: as for lock; callers unlock only what they locked.
        unsafe { libc::pthread_mutex_unlock(self.0.get()) };
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: the mutex is unlocked when its environment is released.
        unsafe { libc::pthread_mutex_destroy(self.0.get()) };
    }
}

/// A process-wide pthread mutex.
struct StaticLock(std::cell::UnsafeCell<libc::pthread_mutex_t>);
// SAFETY: a pthread mutex is meant to be shared between threads.
unsafe impl Sync for StaticLock {}
impl StaticLock {
    fn lock(&self) {
        // SAFETY: statically initialised mutex.
        unsafe { libc::pthread_mutex_lock(self.0.get()) };
    }
    fn unlock(&self) {
        // SAFETY: statically initialised mutex, locked by this thread.
        unsafe { libc::pthread_mutex_unlock(self.0.get()) };
    }
}

static REGISTRY_LOCK: StaticLock =
    StaticLock(std::cell::UnsafeCell::new(libc::PTHREAD_MUTEX_INITIALIZER));
static DBI_LOCK: StaticLock =
    StaticLock(std::cell::UnsafeCell::new(libc::PTHREAD_MUTEX_INITIALIZER));

/// `struct Olaf_DB_Environment`.
struct Environment {
    device: libc::dev_t,
    inode: libc::ino_t,
    path: Vec<u8>,
    env: *mut MDB_env,
    dbi_profile: MDB_dbi,
    dbi_fps: MDB_dbi,
    dbi_resource_map: MDB_dbi,
    references: usize,
    initialized: Lock,
    writer: Lock,
    snapshots: Lock,
    status: c_int,
}

struct Registry(std::cell::UnsafeCell<Vec<*mut Environment>>);
// SAFETY: only touched with REGISTRY_LOCK held.
unsafe impl Sync for Registry {}
static ENVIRONMENTS: Registry = Registry(std::cell::UnsafeCell::new(Vec::new()));

/// `Olaf_DB`.
pub struct OlafDb {
    shared: *mut Environment,
    txn: *mut MDB_txn,
    dbi_profile: MDB_dbi,
    dbi_fps: MDB_dbi,
    dbi_resource_map: MDB_dbi,
    readonly: bool,
    warning_given: bool,
}

impl OlafDb {
    fn shared(&self) -> &Environment {
        // SAFETY: the handle holds a reference on its environment.
        unsafe { &*self.shared }
    }
}

fn strerror(code: c_int) -> String {
    // SAFETY: mdb_strerror returns a NUL-terminated string (LMDB's or strerror's).
    unsafe { CStr::from_ptr(mdb_strerror(code)) }
        .to_string_lossy()
        .into_owned()
}

/// `e_ctx`: on an error, print it and exit with -42.
fn e_ctx(status: c_int, operation: &str, folder: Option<&[u8]>) {
    if status == 0 {
        return;
    }
    eprintf!("Database Error in '{operation}': {}\n", strerror(status));
    if let Some(folder) = folder {
        let folder = String::from_utf8_lossy(folder);
        eprintf!("  Database folder: '{folder}'\n");
        if status == MDB_VERSION_MISMATCH || status == MDB_INVALID {
            eprintf!("  Olaf 3.4 requires LMDB 1.0. Back up older databases and reindex in a new folder or migrate with mdb_dump and mdb_load.\n");
        } else {
            eprintf!("  Hint: Ensure the folder exists and is writable (mkdir -p {folder})\n");
        }
    }
    // SAFETY: C's exit, which flushes C's streams as e_ctx does.
    unsafe { libc::exit(-42) };
}

fn e(status: c_int) {
    e_ctx(status, "database operation", None);
}

fn errno() -> c_int {
    // SAFETY: this thread's errno slot.
    unsafe { *libc::__errno_location() }
}

fn c_path(bytes: &[u8]) -> Vec<u8> {
    let mut v = bytes.to_vec();
    v.push(0);
    v
}

/// `olaf_db_directory`: the canonical path, device and inode of a folder.
fn directory(folder: *const c_char) -> Result<(Vec<u8>, libc::dev_t, libc::ino_t), c_int> {
    // SAFETY: folder is a NUL-terminated string; realpath allocates the result.
    let real = unsafe { libc::realpath(folder, ptr::null_mut()) };
    if real.is_null() {
        return Err(errno());
    }
    // SAFETY: realpath returned a NUL-terminated, malloc'ed string.
    let path = unsafe { CStr::from_ptr(real) }.to_bytes().to_vec();
    // SAFETY: real came from malloc.
    unsafe { libc::free(real.cast()) };
    // SAFETY: stat fills a plain struct.
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    let cpath = c_path(&path);
    // SAFETY: cpath is NUL-terminated and info is writable.
    if unsafe { libc::stat(cpath.as_ptr().cast(), &mut info) } != 0 {
        return Err(errno());
    }
    if info.st_mode & libc::S_IFMT != libc::S_IFDIR {
        return Err(libc::ENOTDIR);
    }
    Ok((path, info.st_dev, info.st_ino))
}

fn data_file(folder: &[u8]) -> Vec<u8> {
    let mut f = folder.to_vec();
    f.extend_from_slice(b"/data.mdb");
    c_path(&f)
}

/// `olaf_db_environment_init`.
fn environment_init(shared: &mut Environment, readonly: bool) -> c_int {
    if readonly {
        let file = data_file(&shared.path);
        // SAFETY: stat fills a plain struct.
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: file is NUL-terminated.
        if unsafe { libc::stat(file.as_ptr().cast(), &mut info) } != 0 {
            return errno();
        }
    }
    let path = c_path(&shared.path);
    // SAFETY: plain LMDB calls with valid pointers; errors are returned.
    unsafe {
        let mut status = mdb_env_create(&mut shared.env);
        if status != 0 {
            return status;
        }
        status = mdb_env_set_maxreaders(shared.env, 1024);
        if status != 0 {
            return status;
        }
        status = mdb_env_set_mapsize(shared.env, 1024 * 1024 * 1024 * 1024);
        if status != 0 {
            return status;
        }
        status = mdb_env_set_maxdbs(shared.env, 3);
        if status != 0 {
            return status;
        }
        status = mdb_env_open(shared.env, path.as_ptr().cast(), MDB_NOTLS, 0o664);
        if status != 0 {
            return status;
        }
        DBI_LOCK.lock();
        let mut txn = ptr::null_mut();
        status = mdb_txn_begin(
            shared.env,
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
                &mut shared.dbi_fps,
            );
        }
        if status == 0 {
            status = mdb_dbi_open(
                txn,
                c"olaf_resource_map".as_ptr(),
                MDB_INTEGERKEY | create,
                &mut shared.dbi_resource_map,
            );
        }
        if status == 0 {
            status = mdb_dbi_open(
                txn,
                c"olaf_profile".as_ptr(),
                create,
                &mut shared.dbi_profile,
            );
            if readonly && status == MDB_NOTFOUND {
                shared.dbi_profile = 0;
                status = 0;
            }
        }
        // Commit even the initial read transaction: this publishes DBI handles.
        if status == 0 {
            status = mdb_txn_commit(txn);
        } else if !txn.is_null() {
            mdb_txn_abort(txn);
        }
        DBI_LOCK.unlock();
        status
    }
}

/// `olaf_db_environment_release`.
fn environment_release(shared: *mut Environment) {
    REGISTRY_LOCK.lock();
    // SAFETY: the caller holds a reference; the registry lock is held.
    unsafe {
        (*shared).references -= 1;
        if (*shared).references == 0 {
            let list = &mut *ENVIRONMENTS.0.get();
            list.retain(|&e| e != shared);
            if !(*shared).env.is_null() {
                mdb_env_close((*shared).env);
            }
            drop(Box::from_raw(shared));
        }
    }
    REGISTRY_LOCK.unlock();
}

/// Opens (or joins) the index in `db_file_folder`.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_new(db_file_folder: *const c_char, readonly: bool) -> *mut OlafDb {
    // SAFETY: the caller passes a NUL-terminated folder.
    let folder = unsafe { c_bytes(db_file_folder) }.to_vec();
    let (path, device, inode) = match directory(db_file_folder) {
        Ok(d) => d,
        Err(status) => {
            e_ctx(status, "database directory", Some(&folder));
            unreachable!("e_ctx exits")
        }
    };
    REGISTRY_LOCK.lock();
    // SAFETY: the registry lock is held.
    let list = unsafe { &mut *ENVIRONMENTS.0.get() };
    let existing = list
        .iter()
        .copied()
        // SAFETY: registered environments stay alive while referenced.
        .find(|&e| unsafe { (*e).device == device && (*e).inode == inode });
    let initialize = existing.is_none();
    let shared = existing.unwrap_or_else(|| {
        let env = Box::into_raw(Box::new(Environment {
            device,
            inode,
            path,
            env: ptr::null_mut(),
            dbi_profile: 0,
            dbi_fps: 0,
            dbi_resource_map: 0,
            references: 0,
            initialized: Lock::new(),
            writer: Lock::new(),
            snapshots: Lock::new(),
            status: 0,
        }));
        // SAFETY: env was just allocated.
        unsafe { (*env).initialized.lock() };
        list.insert(0, env);
        env
    });
    // SAFETY: shared is registered and the registry lock is held.
    unsafe { (*shared).references += 1 };
    REGISTRY_LOCK.unlock();

    // SAFETY: this handle holds a reference on shared from here on.
    let sh = unsafe { &mut *shared };
    if initialize {
        sh.status = environment_init(sh, readonly);
        sh.initialized.unlock();
    } else {
        sh.initialized.lock();
        sh.initialized.unlock();
    }
    let mut status = sh.status;
    let mut txn = ptr::null_mut();
    if status == 0 {
        let lock = if readonly { &sh.snapshots } else { &sh.writer };
        lock.lock();
        if !readonly && sh.dbi_profile == 0 {
            let mut setup = ptr::null_mut();
            // SAFETY: plain LMDB calls on the open environment.
            unsafe {
                status = mdb_txn_begin(sh.env, ptr::null_mut(), 0, &mut setup);
                if status == 0 {
                    DBI_LOCK.lock();
                    sh.snapshots.lock();
                    let mut profile: MDB_dbi = 0;
                    status =
                        mdb_dbi_open(setup, c"olaf_profile".as_ptr(), MDB_CREATE, &mut profile);
                    if status == 0 {
                        status = mdb_txn_commit(setup);
                    } else {
                        mdb_txn_abort(setup);
                    }
                    if status == 0 {
                        sh.dbi_profile = profile;
                    }
                    sh.snapshots.unlock();
                    DBI_LOCK.unlock();
                }
            }
        }
        if status == 0 {
            // SAFETY: plain LMDB call on the open environment.
            status = unsafe {
                mdb_txn_begin(
                    sh.env,
                    ptr::null_mut(),
                    if readonly { MDB_RDONLY } else { 0 },
                    &mut txn,
                )
            };
        }
        if readonly || status != 0 {
            lock.unlock();
        }
    }
    if status != 0 {
        environment_release(shared);
        e_ctx(status, "environment/transaction open", Some(&folder));
        return ptr::null_mut();
    }
    Box::into_raw(Box::new(OlafDb {
        shared,
        txn,
        dbi_profile: sh.dbi_profile,
        dbi_fps: sh.dbi_fps,
        dbi_resource_map: sh.dbi_resource_map,
        readonly,
        warning_given: false,
    }))
}

fn finish(db: *mut OlafDb, commit: bool) {
    // SAFETY: db came from olaf_db_new and is finished once.
    let db = unsafe { Box::from_raw(db) };
    let sh = db.shared();
    sh.snapshots.lock();
    let mut status = 0;
    // SAFETY: the transaction belongs to this handle.
    unsafe {
        if !commit || db.readonly {
            mdb_txn_abort(db.txn);
        } else {
            status = mdb_txn_commit(db.txn);
        }
    }
    sh.snapshots.unlock();
    if !db.readonly {
        sh.writer.unlock();
    }
    if status != 0 {
        eprintf!(
            "Database commit failed for '{}'\n",
            String::from_utf8_lossy(&sh.path)
        );
    }
    environment_release(db.shared);
    drop(db);
    e_ctx(status, "mdb_txn_commit", None);
}

/// Commits and closes the handle.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_destroy(db: *mut OlafDb) {
    finish(db, true);
}

/// Discards the handle's changes and closes it.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_abort(db: *mut OlafDb) {
    finish(db, false);
}

fn val<T>(v: &T) -> MDB_val {
    MDB_val {
        mv_size: std::mem::size_of::<T>(),
        mv_data: (v as *const T).cast_mut().cast(),
    }
}

/// `olaf_db_store_internal`.
fn put_all(db: &OlafDb, keys: *const u64, values: *const u64, size: usize, delete: bool) {
    let sh = db.shared();
    sh.snapshots.lock();
    for i in 0..size {
        // SAFETY: the caller passes `size` keys and values.
        let (k, v) = unsafe { (*keys.add(i), *values.add(i)) };
        let (mut key, mut value) = (val(&k), val(&v));
        // SAFETY: key and value point to live u64s for the call; errors are
        // ignored, as in C.
        unsafe {
            if delete {
                mdb_del(db.txn, db.dbi_fps, &mut key, &mut value);
            } else {
                mdb_put(db.txn, db.dbi_fps, &mut key, &mut value, 0);
            }
        }
    }
    sh.snapshots.unlock();
}

/// Adds fingerprint postings.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_store(
    db: *mut OlafDb,
    keys: *mut u64,
    values: *mut u64,
    size: usize,
) {
    // SAFETY: the caller passes a live handle.
    put_all(unsafe { &*db }, keys, values, size, false);
}

/// Removes fingerprint postings.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_delete(
    db: *mut OlafDb,
    keys: *mut u64,
    values: *mut u64,
    size: usize,
) {
    // SAFETY: the caller passes a live handle.
    put_all(unsafe { &*db }, keys, values, size, true);
}

/// Stores a recording's metadata.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_store_meta_data(
    db: *mut OlafDb,
    key: *mut u32,
    value: *mut OlafResourceMetadata,
) {
    // SAFETY: the caller passes a live handle, key and row.
    let (db, value) = unsafe { (&*db, &*value) };
    // The row's bytes, written field by field so the padding and the bytes
    // after the path are zero (C leaves them uninitialised).
    let mut bytes = [0u8; std::mem::size_of::<OlafResourceMetadata>()];
    let at = |field: usize| field - ptr::from_ref(value) as usize;
    let fingerprints = at(ptr::from_ref(&value.fingerprints) as usize);
    let path = at(value.path.as_ptr() as usize);
    let text = value.path_bytes();
    let text = &text[..text.len().min(511)];
    bytes[..4].copy_from_slice(&value.duration.to_ne_bytes());
    bytes[fingerprints..fingerprints + std::mem::size_of::<c_long>()]
        .copy_from_slice(&value.fingerprints.to_ne_bytes());
    bytes[path..path + text.len()].copy_from_slice(text);
    let mut k = MDB_val {
        mv_size: 4,
        mv_data: key.cast(),
    };
    let mut v = MDB_val {
        mv_size: bytes.len(),
        mv_data: bytes.as_mut_ptr().cast(),
    };
    let sh = db.shared();
    sh.snapshots.lock();
    // SAFETY: k and v point to live data for the call.
    let status = unsafe { mdb_put(db.txn, db.dbi_resource_map, &mut k, &mut v, 0) };
    sh.snapshots.unlock();
    e(status);
}

/// Removes a recording's metadata.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_delete_meta_data(db: *mut OlafDb, key: *mut u32) {
    // SAFETY: the caller passes a live handle.
    let db = unsafe { &*db };
    let row = OlafResourceMetadata::zeroed();
    let mut k = MDB_val {
        mv_size: 4,
        mv_data: key.cast(),
    };
    let mut v = val(&row);
    let sh = db.shared();
    sh.snapshots.lock();
    // SAFETY: k and v point to live data for the call.
    let status = unsafe { mdb_del(db.txn, db.dbi_resource_map, &mut k, &mut v) };
    sh.snapshots.unlock();
    e(status);
}

/// The stored row of recording `key`, or None (C prints a note).
fn find_meta(db: &OlafDb, key: u32) -> Option<OlafResourceMetadata> {
    let mut id = key;
    let mut k = MDB_val {
        mv_size: 4,
        mv_data: (&raw mut id).cast(),
    };
    let mut v = MDB_val {
        mv_size: std::mem::size_of::<OlafResourceMetadata>(),
        mv_data: ptr::null_mut(),
    };
    // SAFETY: k points to a live key; LMDB sets v to its own data.
    let result = unsafe { mdb_get(db.txn, db.dbi_resource_map, &mut k, &mut v) };
    if result == 0 {
        // SAFETY: the stored row has the size of the struct (C reads it the same way).
        let stored = unsafe { ptr::read_unaligned(v.mv_data.cast::<OlafResourceMetadata>()) };
        let mut row = OlafResourceMetadata::zeroed();
        row.set_path(stored.path_bytes());
        row.duration = stored.duration;
        row.fingerprints = stored.fingerprints;
        Some(row)
    } else {
        if result == MDB_NOTFOUND {
            printf!("No meta data with key {key} \n");
        }
        None
    }
}

/// Reads a recording's metadata into `value`.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_find_meta_data(
    db: *mut OlafDb,
    key: *mut u32,
    value: *mut OlafResourceMetadata,
) {
    // SAFETY: the caller passes a live handle and key.
    if let Some(row) = find_meta(unsafe { &*db }, unsafe { *key }) {
        // SAFETY: value points to a writable row; C writes the path,
        // duration and count, nothing else.
        unsafe {
            (*value).set_path(row.path_bytes());
            (*value).duration = row.duration;
            (*value).fingerprints = row.fingerprints;
        }
    }
}

/// Whether recording `key` has metadata.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_has_meta_data(db: *mut OlafDb, key: *mut u32) -> bool {
    // SAFETY: the caller passes a live handle.
    let db = unsafe { &*db };
    let mut k = MDB_val {
        mv_size: 4,
        mv_data: key.cast(),
    };
    let mut v = MDB_val {
        mv_size: std::mem::size_of::<OlafResourceMetadata>(),
        mv_data: ptr::null_mut(),
    };
    // SAFETY: k points to a live key.
    unsafe { mdb_get(db.txn, db.dbi_resource_map, &mut k, &mut v) == 0 }
}

/// `walk_metadata`: every row in key order, until the visitor says stop.
fn walk_metadata(db: &OlafDb, mut visit: impl FnMut(u32, &OlafResourceMetadata) -> bool) -> c_int {
    let mut cursor = ptr::null_mut();
    // SAFETY: plain LMDB cursor calls on this handle's transaction.
    unsafe {
        let mut rc = mdb_cursor_open(db.txn, db.dbi_resource_map, &mut cursor);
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
            if key.mv_size != 4 || value.mv_size != std::mem::size_of::<OlafResourceMetadata>() {
                rc = MDB_CORRUPTED;
                break;
            }
            let id = ptr::read_unaligned(key.mv_data.cast::<u32>());
            let mut row = ptr::read_unaligned(value.mv_data.cast::<OlafResourceMetadata>());
            row.path[511] = 0;
            if !visit(id, &row) {
                rc = libc::ECANCELED;
                break;
            }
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

/// Calls `visit` for each recording, in key order.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_visit_metadata(
    db: *mut OlafDb,
    visit: OlafDbVisitor,
    context: *mut c_void,
) -> bool {
    let Some(visit) = visit else { return false };
    if db.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live handle and a visitor for its context.
    walk_metadata(unsafe { &*db }, |id, row| unsafe {
        visit(context, id, row)
    }) == 0
}

fn count_recording(stats: &mut OlafDbStats, row: &OlafResourceMetadata) {
    stats.total_duration += row.duration;
    stats.total_fingerprints += row.fingerprints;
    stats.song_count += 1;
}

fn stats_walk(db: &OlafDb, verbose: bool) -> OlafDbStats {
    let mut stats = OlafDbStats::default();
    let rc = walk_metadata(db, |id, row| {
        if verbose {
            if stats.song_count == 0 {
                printf!("  key  \tduration(s)\tPrints(#)\tPrints(#/s)\tpath\n");
            }
            let rate = if row.duration > 0.0 {
                row.fingerprints as f32 / row.duration
            } else {
                0.0
            };
            printf!(
                "{id:>12}\t{}s\t{:>6}fps\t{}fps/s\t'",
                fx(row.duration, 3),
                row.fingerprints,
                fx(rate, 3)
            );
            crate::cio::out_bytes(row.path_bytes());
            printf!("'\n");
        }
        count_recording(&mut stats, row);
        true
    });
    e(rc);
    stats
}

use olaf_core::cfmt::fx;

/// Totals over all recordings.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_stats_struct(db: *mut OlafDb) -> OlafDbStats {
    // SAFETY: the caller passes a live handle.
    stats_walk(unsafe { &*db }, false)
}

/// Prints the recording totals, and each recording when `verbose`.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_stats_meta_data(db: *mut OlafDb, verbose: bool) {
    // SAFETY: the caller passes a live handle.
    let stats = stats_walk(unsafe { &*db }, verbose);
    if stats.song_count == 0 {
        printf!("Number of songs (#):\t0\n");
        printf!("Total duration (s):\t{}\n", fx(0.0f32, 3));
        printf!("Avg prints/s (fp/s):\t{}\n", fx(0.0f32, 3));
        return;
    }
    let fps_per_second = stats.total_fingerprints as f32 / stats.total_duration;
    printf!("Number of songs (#):\t{}\n", stats.song_count);
    printf!("Total duration (s):\t{}\n", fx(stats.total_duration, 3));
    printf!("Avg prints/s (fp/s):\t{}\n", fx(fps_per_second, 3));
    printf!("\n");
}

/// Checks or records the extraction profile.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_profile(
    db: *mut OlafDb,
    profile: *const c_char,
    legacy: bool,
) -> bool {
    if db.is_null() || profile.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live handle and a NUL-terminated profile.
    let (db, wanted) = unsafe { (&*db, c_bytes(profile)) };
    if wanted.is_empty() {
        return false;
    }
    if db.dbi_profile == 0 {
        return legacy && db.readonly;
    }
    let name = b"extraction";
    let mut key = MDB_val {
        mv_size: name.len(),
        mv_data: name.as_ptr().cast_mut().cast(),
    };
    let mut actual = MDB_val {
        mv_size: 0,
        mv_data: ptr::null_mut(),
    };
    // SAFETY: plain LMDB calls with live keys on this handle's transaction.
    unsafe {
        let rc = mdb_get(db.txn, db.dbi_profile, &mut key, &mut actual);
        if rc == 0 {
            let stored = std::slice::from_raw_parts(actual.mv_data.cast::<u8>(), actual.mv_size);
            if stored == wanted {
                return true;
            }
            eprintf!("Olaf extraction profile mismatch (expected ");
            crate::cio::err_bytes(wanted);
            eprintf!(", stored ");
            crate::cio::err_bytes(&stored[..stored.len().min(256)]);
            eprintf!(")\n");
            return false;
        }
        if rc != MDB_NOTFOUND {
            return false;
        }
        let mut fps = MDB_stat::default();
        let mut resources = MDB_stat::default();
        if mdb_stat(db.txn, db.dbi_fps, &mut fps) != 0
            || mdb_stat(db.txn, db.dbi_resource_map, &mut resources) != 0
        {
            return false;
        }
        if fps.ms_entries != 0 || resources.ms_entries != 0 {
            return legacy;
        }
        if db.readonly {
            return true;
        }
        let mut expected = MDB_val {
            mv_size: wanted.len(),
            mv_data: wanted.as_ptr().cast_mut().cast(),
        };
        let sh = db.shared();
        sh.snapshots.lock();
        let rc = mdb_put(
            db.txn,
            db.dbi_profile,
            &mut key,
            &mut expected,
            MDB_NOOVERWRITE,
        );
        sh.snapshots.unlock();
        rc == 0
    }
}

/// Copies the postings with keys in `lo..=hi`, at most `cap`; returns
/// `cap + 1` if there are more, or `SIZE_MAX` on an error.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_range(
    db: *mut OlafDb,
    mut lo: u64,
    hi: u64,
    out: *mut OlafDbHit,
    cap: usize,
) -> usize {
    if db.is_null() || (out.is_null() && cap != 0) || cap >= usize::MAX - 1 {
        return usize::MAX;
    }
    if lo > hi {
        return 0;
    }
    // SAFETY: the caller passes a live handle.
    let db = unsafe { &*db };
    let mut cursor = ptr::null_mut();
    // SAFETY: plain LMDB cursor calls; out has room for cap hits.
    unsafe {
        if mdb_cursor_open(db.txn, db.dbi_fps, &mut cursor) != 0 {
            return usize::MAX;
        }
        let mut key = MDB_val {
            mv_size: 8,
            mv_data: (&raw mut lo).cast(),
        };
        let mut value = MDB_val {
            mv_size: 0,
            mv_data: ptr::null_mut(),
        };
        let mut n = 0usize;
        let mut rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_SET_RANGE);
        while rc == 0 {
            if key.mv_size != 8 || value.mv_size != 8 {
                n = usize::MAX;
                break;
            }
            let current = ptr::read_unaligned(key.mv_data.cast::<u64>());
            if current > hi {
                break;
            }
            if n == cap {
                n += 1;
                break;
            }
            out.add(n).write(OlafDbHit {
                key: current,
                value: ptr::read_unaligned(value.mv_data.cast::<u64>()),
            });
            n += 1;
            rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT);
        }
        mdb_cursor_close(cursor);
        if rc == 0 || rc == MDB_NOTFOUND {
            n
        } else {
            usize::MAX
        }
    }
}

/// `olaf_db_find`.
fn find(db: &mut OlafDb, mut start_key: u64, stop_key: u64, results: &mut [u64]) -> usize {
    let mut cursor = ptr::null_mut();
    // SAFETY: plain LMDB cursor calls on this handle's transaction.
    e(unsafe { mdb_cursor_open(db.txn, db.dbi_fps, &mut cursor) });
    let mut s: u64 = 0;
    let mut key = MDB_val {
        mv_size: 8,
        mv_data: (&raw mut start_key).cast(),
    };
    let mut value = MDB_val {
        mv_size: 8,
        mv_data: (&raw mut s).cast(),
    };
    let mut index = 0;
    let mut number_of_results = 0;
    // SAFETY: as above. Like C, the key and value are read even when the
    // positioning fails: they then still point at start_key and s.
    unsafe {
        // C reads the result of the positioning only through the loop below.
        mdb_cursor_get(cursor, &mut key, &mut value, MDB_SET_RANGE);
        loop {
            let key_int = ptr::read_unaligned(key.mv_data.cast::<u64>());
            let value_int = ptr::read_unaligned(value.mv_data.cast::<u64>());
            if key_int > stop_key {
                break;
            }
            if index >= results.len() {
                if !db.warning_given {
                    db.warning_given = true;
                    eprintf!("Warning: Results full, expected less than {} hash collisions, configure config->maxDBCollisions to a higher number for larger indexex \n", results.len());
                }
                break;
            }
            if value_int != 0 {
                results[index] = value_int;
                index += 1;
                number_of_results = index;
            }
            let mut rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT_DUP);
            if rc == MDB_NOTFOUND {
                rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT);
            }
            if rc != 0 {
                break;
            }
        }
        mdb_cursor_close(cursor);
    }
    number_of_results
}

/// Posting values of keys in `start_key..=stop_key`, at most `results_size`.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_find(
    db: *mut OlafDb,
    start_key: u64,
    stop_key: u64,
    results: *mut u64,
    results_size: usize,
) -> usize {
    // SAFETY: the caller passes a live handle and room for results_size values.
    let (db, results) = unsafe {
        (
            &mut *db,
            if results_size == 0 {
                &mut [][..]
            } else {
                std::slice::from_raw_parts_mut(results, results_size)
            },
        )
    };
    find(db, start_key, stop_key, results)
}

/// Whether any key in `start_key..=stop_key` has a posting.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_find_single(
    db: *mut OlafDb,
    start_key: u64,
    stop_key: u64,
) -> bool {
    let mut results = [0u64; 1];
    // SAFETY: the caller passes a live handle.
    find(unsafe { &mut *db }, start_key, stop_key, &mut results) != 0
}

/// `olaf_db_size`: the size of `data.mdb`.
fn size(db: &OlafDb) -> Option<u64> {
    let file = data_file(&db.shared().path);
    // SAFETY: stat fills a plain struct.
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: file is NUL-terminated.
    let ok = unsafe { libc::stat(file.as_ptr().cast(), &mut info) } == 0 && info.st_size >= 0;
    ok.then_some(info.st_size as u64)
}

/// File size, posting count and B-tree shape.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_storage(db: *mut OlafDb, out: *mut OlafDbStorage) -> bool {
    if db.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live handle and a writable struct.
    let (db, out) = unsafe { (&*db, &mut *out) };
    let mut stats = MDB_stat::default();
    // SAFETY: plain LMDB call on this handle's transaction.
    if unsafe { mdb_stat(db.txn, db.dbi_fps, &mut stats) } != 0 {
        return false;
    }
    let Some(bytes) = size(db) else { return false };
    out.file_bytes = bytes;
    out.entries = stats.ms_entries as u64;
    out.page_size = stats.ms_psize;
    out.depth = stats.ms_depth;
    true
}

/// `olaf_db_stats_verbose`: every posting.
fn stats_verbose(db: &OlafDb) {
    let mut cursor = ptr::null_mut();
    // SAFETY: plain LMDB cursor calls on this handle's transaction.
    e(unsafe { mdb_cursor_open(db.txn, db.dbi_fps, &mut cursor) });
    let mut k: u64 = 0;
    let mut v: u64 = 0;
    let mut key = MDB_val {
        mv_size: 8,
        mv_data: (&raw mut k).cast(),
    };
    let mut value = MDB_val {
        mv_size: 8,
        mv_data: (&raw mut v).cast(),
    };
    // SAFETY: as above; LMDB points key and value at 8-byte items.
    unsafe {
        let mut rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_SET_RANGE);
        if rc != 0 {
            printf!("Total fingerprints:\t0\n");
            // C returns here without closing the cursor.
            return;
        }
        let mut number_of_fps: u64 = 0;
        printf!("  key  \tduration(s)\tPrints(#)\tPrints(#/s)\tpath\n");
        loop {
            let hash = ptr::read_unaligned(key.mv_data.cast::<u64>());
            let val = ptr::read_unaligned(value.mv_data.cast::<u64>());
            let ref_t1 = (val >> 32) as u32 as i32;
            let ref_id = val as u32 as i32;
            number_of_fps += 1;
            printf!("{number_of_fps:>12}\t{hash:>12}: [{ref_id:>8},{ref_t1:>8}]\n");
            rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT_DUP);
            if rc == MDB_NOTFOUND {
                rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT);
            }
            if rc != 0 {
                break;
            }
        }
        printf!("Total fingerprints:\t{number_of_fps}\n");
    }
}

/// Prints index statistics, and every posting when `verbose`.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_stats(db: *mut OlafDb, verbose: bool) {
    if verbose {
        // SAFETY: the caller passes a live handle.
        stats_verbose(unsafe { &*db });
    }
    // SAFETY: as above.
    unsafe { olaf_db_print_stats(db, true) };
}

/// Prints the LMDB statistics and the recording totals.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_print_stats(db: *mut OlafDb, include_files: bool) {
    // SAFETY: the caller passes a live handle.
    let d = unsafe { &*db };
    let mut stats = MDB_stat::default();
    // SAFETY: plain LMDB call on this handle's transaction.
    let err = unsafe { mdb_stat(d.txn, d.dbi_fps, &mut stats) };
    if err == 0 {
        printf!("[MDB database statistics]\n");
        printf!("=========================\n");
        printf!("> Size of database page:        {}\n", stats.ms_psize);
        printf!("> Depth of the B-tree:          {}\n", stats.ms_depth);
        printf!(
            "> Number of items in databases: {}\n",
            stats.ms_entries as c_int
        );
        let bytes = size(d).unwrap_or(0);
        printf!(
            "> File size of the databases:   {}MB\n",
            bytes / (1024 * 1024)
        );
        printf!("=========================\n\n");
        // SAFETY: as above.
        unsafe { olaf_db_stats_meta_data(db, include_files) };
    } else {
        eprintf!(
            "Can't retrieve the database statistics: {}\n",
            strerror(err)
        );
    }
}

/// `cache_line`: one complete line of at most 510 bytes, without its end.
///
/// # Safety
/// `fp` is an open C stream.
unsafe fn cache_line(fp: *mut libc::FILE, line: &mut [u8; 512]) -> bool {
    // SAFETY: line has 512 bytes; fgets writes at most that, NUL included.
    if unsafe { libc::fgets(line.as_mut_ptr().cast(), 512, fp) }.is_null() {
        return false;
    }
    let mut n = line.iter().position(|&b| b == 0).unwrap_or(511);
    if n == 0 || line[n - 1] != b'\n' {
        return false;
    }
    n -= 1;
    line[n] = 0;
    if n != 0 && line[n - 1] == b'\r' {
        line[n - 1] = 0;
    }
    true
}

/// `cache_row`: parses a cache row with C's `strtod` and `strtoull`.
fn cache_row(line: &mut [u8; 512], full: bool, key: &mut u64, time: &mut u64) -> bool {
    let columns = if full { 10 } else { 2 };
    let base = line.as_mut_ptr().cast::<c_char>();
    let mut p = base;
    // SAFETY: p walks a NUL-terminated buffer and never passes its NUL.
    unsafe {
        let at = |p: *mut c_char| *p as u8;
        for i in 0..columns {
            while at(p) == b' ' || at(p) == b'\t' {
                p = p.add(1);
            }
            if !at(p).is_ascii_digit() {
                return false;
            }
            if i != 0 && i % 3 == 0 {
                let mut end = p;
                let magnitude = libc::strtod(p, &mut end);
                p = end;
                if !magnitude.is_finite() {
                    return false;
                }
            } else {
                *libc::__errno_location() = 0;
                let mut end = p;
                let value = libc::strtoull(p, &mut end, 10);
                p = end;
                if errno() != 0 || (i != 0 && value > u64::from(u32::MAX)) {
                    return false;
                }
                if i == 0 {
                    *key = value;
                }
                if i == 1 {
                    *time = value;
                }
            }
            while at(p) == b' ' || at(p) == b'\t' {
                p = p.add(1);
            }
            if i + 1 == columns {
                return at(p) == 0;
            }
            if at(p) != b',' {
                return false;
            }
            p = p.add(1);
        }
    }
    false
}

/// Imports `expected_count` rows of a CSV fingerprint cache for recording `id`.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_import(
    db: *mut OlafDb,
    path: *const c_char,
    id: u32,
    expected_count: u64,
) -> bool {
    if db.is_null() || path.is_null() {
        return false;
    }
    // SAFETY: the caller passes a live handle.
    let db = unsafe { &*db };
    if db.readonly {
        return false;
    }
    // SAFETY: path is NUL-terminated.
    let fp = unsafe { libc::fopen(path, c"rb".as_ptr()) };
    if fp.is_null() {
        return false;
    }
    let mut line = [0u8; 512];
    // SAFETY: fp is open until fclose below.
    let mut ok = unsafe { cache_line(fp, &mut line) };
    let text = |l: &[u8; 512]| {
        let n = l.iter().position(|&b| b == 0).unwrap_or(512);
        l[..n].to_vec()
    };
    let header = text(&line);
    let full = ok && header == b"fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3";
    ok = ok && (full || header == b"fp_hash, t1");
    let mut row = 0;
    while ok && row < expected_count {
        let (mut key, mut time) = (0u64, 0u64);
        // SAFETY: fp is open.
        ok =
            unsafe { cache_line(fp, &mut line) } && cache_row(&mut line, full, &mut key, &mut time);
        if !ok {
            break;
        }
        let value = (time << 32) | u64::from(id);
        let (mut k, mut v) = (val(&key), val(&value));
        let sh = db.shared();
        sh.snapshots.lock();
        // SAFETY: k and v point to live u64s.
        let rc = unsafe { mdb_put(db.txn, db.dbi_fps, &mut k, &mut v, 0) };
        sh.snapshots.unlock();
        ok = rc == 0;
        row += 1;
    }
    // SAFETY: fp is open until fclose.
    unsafe {
        ok = ok && libc::fgetc(fp) == libc::EOF && libc::ferror(fp) == 0;
        libc::fclose(fp) == 0 && ok
    }
}

/// Jenkins one-at-a-time hash of the bytes.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_string_hash(key: *const c_char, len: usize) -> u32 {
    // SAFETY: the caller passes len bytes.
    olaf_core::meta::string_hash(unsafe { bytes(key, len) })
}

/// The identifier of a recording: a number as is, anything else hashed.
#[no_mangle]
pub unsafe extern "C" fn olaf_db_identifier_id(identifier: *const c_char, len: usize) -> u32 {
    // SAFETY: the caller passes len bytes.
    olaf_core::meta::identifier_id(unsafe { bytes(identifier, len) })
}

unsafe fn bytes<'a>(p: *const c_char, len: usize) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    // SAFETY: the caller passes len bytes at p.
    unsafe { std::slice::from_raw_parts(p.cast::<u8>(), len) }
}

/// The matcher's view of a handle.
pub struct DbIndex(pub *mut OlafDb);

impl Index for DbIndex {
    fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        // SAFETY: the matcher's database outlives its calls.
        find(unsafe { &mut *self.0 }, start, stop, results)
    }

    #[allow(clippy::useless_conversion, reason = "c_long is i32 on 32-bit targets")]
    fn find_meta_data(&mut self, id: u32) -> Option<Metadata> {
        // SAFETY: as above.
        find_meta(unsafe { &*self.0 }, id)
            .map(|row| Metadata::new(row.duration, i64::from(row.fingerprints), row.path_bytes()))
    }
}
