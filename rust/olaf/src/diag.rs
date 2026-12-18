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

/// Receives one diagnostic line, without its newline.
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
    {
        let f = SINK.load(Ordering::Acquire);
        if f != 0 {
            // SAFETY: SINK only ever holds 0 or a `Sink` stored by set_sink.
            let sink: Sink = unsafe { core::mem::transmute::<usize, Sink>(f) };
            sink(args);
        }
    }
}

/// `fprintf(stderr, ...)` with a trailing newline, routed through [`emit`].
#[macro_export]
macro_rules! ceprintln {
    ($($arg:tt)*) => { $crate::diag::emit(format_args!($($arg)*)) };
}
