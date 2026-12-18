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
