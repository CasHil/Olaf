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

//! Diagnostics: the messages the C code prints to `stderr`.
//!
//! With the `std` feature they go to standard error (or to the calling
//! thread's capture, see `out::capture`). Without it there is no standard
//! error, so they go to a function the application installs with
//! [`set_sink`], for example one that writes to a serial port, as the C
//! ESP32 sketches' `stderr` does. Until then they are dropped.

use core::fmt::Arguments;

#[cfg(not(feature = "std"))]
use core::sync::atomic::{AtomicUsize, Ordering};

/// Receives diagnostic text exactly as C writes it to `stderr`: usually one
/// line with its newline, sometimes text without one.
pub type Sink = fn(Arguments<'_>);

#[cfg(not(feature = "std"))]
static SINK: AtomicUsize = AtomicUsize::new(0);

/// Sends diagnostics to `sink` (only without the `std` feature).
#[cfg(not(feature = "std"))]
pub fn set_sink(sink: Sink) {
    SINK.store(sink as usize, Ordering::Release);
}

/// Writes one diagnostic line.
pub fn emit(args: Arguments<'_>) {
    #[cfg(feature = "std")]
    crate::out::eprint_line(args);
    #[cfg(not(feature = "std"))]
    emit_raw(format_args!("{args}\n"));
}

/// Writes diagnostic text without adding a newline (only without `std`).
#[cfg(not(feature = "std"))]
pub fn emit_raw(args: Arguments<'_>) {
    let f = SINK.load(Ordering::Acquire);
    if f != 0 {
        // SAFETY: SINK only ever holds 0 or a `Sink` stored by set_sink.
        let sink: Sink = unsafe { core::mem::transmute::<usize, Sink>(f) };
        sink(args);
    }
}

/// `fprintf(stderr, ...)` with a trailing newline, routed through [`emit`].
#[macro_export]
macro_rules! ceprintln {
    ($($arg:tt)*) => { $crate::diag::emit(format_args!($($arg)*)) };
}
