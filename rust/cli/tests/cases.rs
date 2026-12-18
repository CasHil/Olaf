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

//! Replays every case in `rust/cli-cases/` against the Rust `olaf`.
//!
//! The cases were recorded from upstream's Zig CLI
//! (rust/bench/record_cli_cases.sh), so this is a differential check: any
//! byte that differs from upstream fails it, except for `[..]` (times,
//! speeds and FFmpeg's pointers), which matches any text within a line.

#[path = "../../olaf/tests/common/mod.rs"]
mod common;

/// Cases this build does not cover yet: `olaf print` needs the diagnostics
/// stream of the spectral backends (PARITY.md, phase 4).
const PENDING: &[&str] = &["print"];

#[test]
fn every_recorded_case_matches_upstream() {
    let script = common::rust_dir().join("cli").join("cli_session.sh");
    common::replay_with(
        &script,
        "cli-cases",
        env!("CARGO_BIN_EXE_olaf"),
        60,
        PENDING,
    );
}
