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

//! Zig's `std.log` lines on standard error, at the CLI's `info` level.

use std::io::Write as _;

fn line(prefix: &str, args: std::fmt::Arguments<'_>) {
    olaf::out::flush();
    let text = format!("{prefix}{args}\n");
    let _ = std::io::stderr().lock().write_all(text.as_bytes());
}

/// `std.log.err`: `error: ...`.
pub fn err(args: std::fmt::Arguments<'_>) {
    line("error: ", args);
}

/// `std.log.warn`: `warning: ...`.
pub fn warn(args: std::fmt::Arguments<'_>) {
    line("warning: ", args);
}

/// `std.log.scoped(.olaf_cli).err`: `error(olaf_cli): ...`.
pub fn err_scoped(args: std::fmt::Arguments<'_>) {
    line("error(olaf_cli): ", args);
}

/// A `std.log.scoped(scope)` line: "info(olaf_rest): ...".
pub fn scoped(level: &str, scope: &str, args: std::fmt::Arguments<'_>) {
    line(&format!("{level}({scope}): "), args);
}
