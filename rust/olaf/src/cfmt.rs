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

//! Number formatting that matches glibc's `printf`.
//!
//! Rust's `{:.N}` already rounds the exact binary value half to even, like
//! glibc. Only non-finite values differ: glibc prints `inf`, `-inf`, `nan` and
//! `-nan` (a NaN with its sign bit set, which `0.0 / 0.0` yields on x86).

use core::fmt;

/// A float printed like `printf("%.Nf")`.
pub struct Fixed(pub f64, pub usize);

impl fmt::Display for Fixed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (v, p) = (self.0, self.1);
        if v.is_nan() {
            return f.write_str(if v.is_sign_negative() { "-nan" } else { "nan" });
        }
        if v.is_infinite() {
            return f.write_str(if v < 0.0 { "-inf" } else { "inf" });
        }
        write!(f, "{:.*}", p, v)
    }
}

/// Shorthand for [`Fixed`].
pub fn fx(v: impl Into<f64>, precision: usize) -> Fixed {
    Fixed(v.into(), precision)
}

/// The prefix of `s` that C's `strtod` would read, without leading blanks
/// (callers skip those): returns the value and how many bytes it used, or
/// `(0.0, 0)` when there is no number. Covers decimal and hexadecimal
/// floats, `inf`, `infinity` and `nan`, with an optional sign.
pub fn strtod(s: &[u8]) -> (f64, usize) {
    let mut at = 0;
    let negative = match s.first() {
        Some(b'-') => {
            at = 1;
            true
        }
        Some(b'+') => {
            at = 1;
            false
        }
        _ => false,
    };
    let rest = &s[at..];
    let starts = |word: &[u8]| {
        rest.get(..word.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(word))
    };
    let sign = |v: f64| if negative { -v } else { v };
    if starts(b"infinity") {
        return (sign(f64::INFINITY), at + 8);
    }
    if starts(b"inf") {
        return (sign(f64::INFINITY), at + 3);
    }
    if starts(b"nan") {
        return (sign(f64::NAN), at + 3);
    }
    let hex = starts(b"0x")
        && rest
            .get(2)
            .is_some_and(|c| c.is_ascii_hexdigit() || *c == b'.');
    if hex {
        let (mut value, mut i, mut any_digit, mut scale) = (0f64, 2, false, 0i32);
        let mut dot = false;
        while let Some(&c) = rest.get(i) {
            if c == b'.' && !dot {
                dot = true;
            } else if let Some(d) = (c as char).to_digit(16) {
                value = value * 16.0 + f64::from(d);
                any_digit = true;
                if dot {
                    scale -= 4;
                }
            } else {
                break;
            }
            i += 1;
        }
        if !any_digit {
            return (0.0, at + 1); // just the "0"
        }
        if matches!(rest.get(i), Some(b'p' | b'P')) {
            let (exp, used) = exponent(&rest[i + 1..]);
            if used > 0 {
                scale = scale.saturating_add(exp);
                i += 1 + used;
            }
        }
        return (sign(libm::ldexp(value, scale)), at + i);
    }
    let mut i = 0;
    let mut digits = 0;
    while rest.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
        digits += 1;
    }
    if rest.get(i) == Some(&b'.') {
        i += 1;
        while rest.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return (0.0, 0);
    }
    if matches!(rest.get(i), Some(b'e' | b'E')) {
        let (_, used) = exponent(&rest[i + 1..]);
        if used > 0 {
            i += 1 + used;
        }
    }
    let text = core::str::from_utf8(&rest[..i]).unwrap_or("0");
    // A lone trailing dot ("5.") is valid C but not valid Rust.
    let value: f64 = text.trim_end_matches('.').parse().unwrap_or(0.0);
    (sign(value), at + i)
}

/// A signed decimal exponent and the bytes it used (0 when there is none).
fn exponent(s: &[u8]) -> (i32, usize) {
    let (negative, start) = match s.first() {
        Some(b'-') => (true, 1),
        Some(b'+') => (false, 1),
        _ => (false, 0),
    };
    let mut i = start;
    let mut value: i32 = 0;
    while let Some(&c) = s.get(i).filter(|c| c.is_ascii_digit()) {
        value = value.saturating_mul(10).saturating_add(i32::from(c - b'0'));
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    (if negative { -value } else { value }, i)
}

#[cfg(test)]
mod strtod_tests {
    use super::strtod;

    fn same(s: &str, value: f64, used: usize) {
        let (v, n) = strtod(s.as_bytes());
        assert_eq!(n, used, "{s}");
        assert!(
            v.to_bits() == value.to_bits() || (v.is_nan() && value.is_nan()),
            "{s}: {v} != {value}"
        );
    }

    #[test]
    fn decimal() {
        same("1.5e3x", 1500.0, 5);
        same("-2.25", -2.25, 5);
        same("+7", 7.0, 2);
        same("5.", 5.0, 2);
        same(".5", 0.5, 2);
        same("1e", 1.0, 1);
        same("1e+", 1.0, 1);
        same("2E-2", 0.02, 4);
        same("3e+1", 30.0, 4);
        same("1e400", f64::INFINITY, 5);
        same("12345678901234567890", 12_345_678_901_234_567_890.0, 20);
        same("e5", 0.0, 0);
        same(".", 0.0, 0);
        same("-", 0.0, 0);
        same("", 0.0, 0);
        same("x", 0.0, 0);
    }

    #[test]
    fn hexadecimal() {
        same("0x1.8p1", 3.0, 7);
        same("0X10", 16.0, 4);
        same("-0x.8", -0.5, 5);
        same("0x1p-1", 0.5, 6);
        same("0x1P+2,", 4.0, 6);
        same("0x1p", 1.0, 3);
        same("0xA.8", 10.5, 5);
        same("0x", 0.0, 1);
        same("0xg", 0.0, 1);
        same("0x.p1", 0.0, 1);
        same("0x1p99999999999", f64::INFINITY, 15);
    }

    #[test]
    fn named() {
        same("inf", f64::INFINITY, 3);
        same("-INFINITY!", f64::NEG_INFINITY, 9);
        same("+Infx", f64::INFINITY, 4);
        same("nan", f64::NAN, 3);
        same("-NaN", f64::NAN, 4);
        assert!(strtod(b"-nan").0.is_sign_negative());
        same("in", 0.0, 0);
    }
}
