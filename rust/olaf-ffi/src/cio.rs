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

//! Output through C's standard streams.
//!
//! The C library prints with `printf` and `fprintf(stderr, ...)`. Writing the
//! same bytes to the same `FILE` objects keeps C's buffering: a host program
//! (or the Python wrapper's own C callbacks) that also prints with C stdio
//! sees its output and the library's in the same order as with the C build.

use std::ffi::c_void;
use std::fmt::Write as _;

extern "C" {
    static mut stdout: *mut libc::FILE;
    static mut stderr: *mut libc::FILE;
}

fn write(file: *mut libc::FILE, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    // SAFETY: file is C's stdout or stderr, open for the life of the process;
    // bytes is a live slice.
    unsafe { libc::fwrite(bytes.as_ptr().cast::<c_void>(), 1, bytes.len(), file) };
}

/// Writes bytes to C's `stdout`.
pub fn out_bytes(bytes: &[u8]) {
    // SAFETY: reading the glibc `stdout` pointer, which C initialises before main.
    write(unsafe { stdout }, bytes);
}

/// Writes bytes to C's `stderr`.
pub fn err_bytes(bytes: &[u8]) {
    // SAFETY: reading the glibc `stderr` pointer, which C initialises before main.
    write(unsafe { stderr }, bytes);
}

/// `printf` replacement: formats and writes to C's `stdout`.
pub fn out(args: std::fmt::Arguments<'_>) {
    let mut s = String::new();
    let _ = s.write_fmt(args);
    out_bytes(s.as_bytes());
}

/// `fprintf(stderr, ...)` replacement.
pub fn err(args: std::fmt::Arguments<'_>) {
    let mut s = String::new();
    let _ = s.write_fmt(args);
    err_bytes(s.as_bytes());
}

/// `printf` to C's `stdout`.
#[macro_export]
macro_rules! printf {
    ($($arg:tt)*) => { $crate::cio::out(format_args!($($arg)*)) };
}

/// `fprintf(stderr, ...)`.
#[macro_export]
macro_rules! eprintf {
    ($($arg:tt)*) => { $crate::cio::err(format_args!($($arg)*)) };
}

/// The bytes of a NUL-terminated C string, without the NUL.
///
/// # Safety
/// `p` is NULL or points to a NUL-terminated string.
pub unsafe fn c_bytes<'a>(p: *const libc::c_char) -> &'a [u8] {
    if p.is_null() {
        return b"(null)";
    }
    // SAFETY: the caller guarantees a NUL-terminated string.
    unsafe { std::ffi::CStr::from_ptr(p) }.to_bytes()
}
