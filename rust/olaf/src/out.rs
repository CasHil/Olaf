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

//! Buffered standard output shared by the whole process.
//!
//! C's `printf` writes to a fully buffered `stdout` when it is a pipe or file,
//! and `exit` flushes it. This module gives Rust the same behaviour: writes go
//! to one process-wide buffer that [`exit`] flushes before terminating.

use std::io::{BufWriter, Stdout, Write};
use std::sync::{Mutex, OnceLock};

fn stdout() -> &'static Mutex<BufWriter<Stdout>> {
    static OUT: OnceLock<Mutex<BufWriter<Stdout>>> = OnceLock::new();
    OUT.get_or_init(|| Mutex::new(BufWriter::with_capacity(1 << 16, std::io::stdout())))
}

/// Write formatted text to the shared standard output buffer.
pub fn write_fmt(args: std::fmt::Arguments<'_>) {
    let captured = CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(buf) => {
            let _ = buf.stdout.write_fmt(args);
            true
        }
        None => false,
    });
    if captured {
        return;
    }
    let mut out = stdout().lock().unwrap_or_else(|e| e.into_inner());
    // A closed pipe is ignored, as printf ignores EPIPE once SIGPIPE is handled.
    let _ = out.write_fmt(args);
}

/// Flush the shared standard output buffer.
pub fn flush() {
    let mut out = stdout().lock().unwrap_or_else(|e| e.into_inner());
    let _ = out.flush();
}

/// Flush standard output and terminate with the C exit status `code`.
pub fn exit(code: i32) -> ! {
    flush();
    std::process::exit(code)
}

/// `printf` replacement that writes to the shared buffer.
#[macro_export]
macro_rules! cprint {
    ($($arg:tt)*) => { $crate::out::write_fmt(format_args!($($arg)*)) };
}

/// Write raw bytes (for example a path that is not UTF-8) to the shared buffer.
pub fn write_bytes(bytes: &[u8]) {
    let captured = CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(buf) => {
            buf.stdout.extend_from_slice(bytes);
            true
        }
        None => false,
    });
    if captured {
        return;
    }
    let mut out = stdout().lock().unwrap_or_else(|e| e.into_inner());
    let _ = out.write_all(bytes);
}

/// Write raw bytes to standard error, or to this thread's capture.
pub fn write_stderr(bytes: &[u8]) {
    CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(buf) => buf.stderr.push_str(&String::from_utf8_lossy(bytes)),
        None => {
            let _ = std::io::stderr().write_all(bytes);
        }
    });
}

/// Output a worker thread produced while [`capture`] was active.
#[derive(Default)]
pub struct Captured {
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Captured {
    /// Writes the captured output: standard output to the shared buffer,
    /// standard error directly.
    pub fn emit(&self) {
        write_bytes(&self.stdout);
        eprint!("{}", self.stderr);
    }
}

thread_local! {
    static CAPTURE: std::cell::RefCell<Option<Captured>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` on this thread with [`cprint!`] and [`ceprintln!`] output
/// captured. Returns the result and the output, so a coordinating thread can
/// write the output of several workers in a fixed order.
pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Captured) {
    let previous = CAPTURE.with(|c| c.borrow_mut().replace(Captured::default()));
    let result = f();
    let captured = CAPTURE.with(|c| std::mem::replace(&mut *c.borrow_mut(), previous));
    (result, captured.unwrap_or_default())
}

/// Write one line to standard error, or to this thread's capture while
/// [`capture`] is active.
pub fn eprint_line(args: std::fmt::Arguments<'_>) {
    CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(buf) => {
            use std::fmt::Write as _;
            let _ = buf.stderr.write_fmt(args);
            buf.stderr.push('\n');
        }
        None => eprintln!("{args}"),
    })
}
