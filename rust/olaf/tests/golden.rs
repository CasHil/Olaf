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

//! Replays every case in `rust/app-cases/` against `olaf_rs`.
//!
//! The cases were recorded from the C binary (`olaf_c`), so this test is a
//! differential check: any byte that differs from C fails it. A `[..]` in an
//! expected line matches any text within that line (CPU times, temp paths).

mod common;

use common::line_matches;

#[test]
fn every_recorded_case_matches_c() {
    common::replay("app-cases", env!("CARGO_BIN_EXE_olaf_rs"), 63);
}

#[test]
fn wildcard_matching() {
    assert!(line_matches("Stored 5 fp's [..]", "Stored 5 fp's in 0.1s"));
    assert!(line_matches("a[..]c[..]e", "abcde"));
    assert!(!line_matches("a[..]c", "abd"));
    assert!(!line_matches("abc", "abcd"));
    assert!(line_matches("[..]", ""));
}

/// Runs `olaf_rs` through `rust/olaf_session.sh`; returns stdout and stderr.
fn session(args: &[&str]) -> (String, String) {
    let out = std::process::Command::new("sh")
        .arg(common::rust_dir().join("olaf_session.sh"))
        .arg(env!("CARGO_BIN_EXE_olaf_rs"))
        .args(args)
        .output()
        .expect("run olaf_session.sh");
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (text(&out.stdout), text(&out.stderr))
}

/// `--threads N` is the Rust binary's own option, so no C case covers it.
#[test]
fn threads_option() {
    let files = ["@drese-midi", "a", "@solo-trumpet", "b"];
    let (serial, _) = session(&[&["print"][..], &files].concat());
    let (parallel, _) = session(&[&["print", "--threads", "2"][..], &files].concat());
    // Without the first line, which echoes the arguments.
    let strip = |s: &str| s.lines().skip(1).collect::<Vec<_>>().join("\n");
    assert!(serial.lines().count() > 10, "{serial}");
    assert_eq!(strip(&serial), strip(&parallel));

    let (stdout, stderr) = session(&["print", "--threads", "0", "@drese-midi", "a"]);
    assert!(stdout.ends_with("[exit 253]\n"), "{stdout}");
    assert_eq!(stderr, "Error: --threads needs a positive number\n");
}
