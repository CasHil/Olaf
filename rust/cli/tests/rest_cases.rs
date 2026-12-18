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

//! Replays every case in `rust/rest-cases/` against the Rust `olaf`: REST
//! servers, the load balancer, the clients and the web page, as recorded
//! from upstream's Zig CLI (rust/bench/record_rest_cases.sh). `[..]`
//! (times and speeds) matches any text within a line.

#[path = "../../olaf/tests/common/mod.rs"]
mod common;

#[test]
fn every_recorded_rest_session_matches_upstream() {
    let script = common::rust_dir().join("cli").join("rest_session.sh");
    common::replay_with(&script, "rest-cases", env!("CARGO_BIN_EXE_olaf"), 10, &[]);
}
