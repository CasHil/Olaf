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
    let mut out = stdout().lock().unwrap_or_else(|e| e.into_inner());
    let _ = out.write_all(bytes);
}

thread_local! {
    static CAPTURE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Write one line to standard error, or to this thread's capture buffer while
/// [`capture_stderr`] is active. Worker threads use this so the main thread
/// can print their messages in input order.
pub fn eprint_line(args: std::fmt::Arguments<'_>) {
    CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(buf) => {
            use std::fmt::Write as _;
            let _ = buf.write_fmt(args);
            buf.push('\n');
        }
        None => eprintln!("{args}"),
    })
}

/// Run `f` with this thread's [`ceprintln!`] output captured. Returns the
/// result and everything it would have written to standard error.
pub fn capture_stderr<T>(f: impl FnOnce() -> T) -> (T, String) {
    let previous = CAPTURE.with(|c| c.borrow_mut().replace(String::new()));
    let result = f();
    let captured = CAPTURE.with(|c| std::mem::replace(&mut *c.borrow_mut(), previous));
    (result, captured.unwrap_or_default())
}

/// `eprintln!` that can be captured per thread (see [`capture_stderr`]).
#[macro_export]
macro_rules! ceprintln {
    ($($arg:tt)*) => { $crate::out::eprint_line(format_args!($($arg)*)) };
}
