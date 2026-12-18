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

/// A float printed like `printf("%.Ng")`.
pub struct General(pub f64, pub usize);

impl fmt::Display for General {
    #[allow(clippy::many_single_char_names, reason = "printf's names")]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = self.0;
        if !v.is_finite() {
            return Fixed(v, 0).fmt(f);
        }
        let p = self.1.max(1);
        // `{:e}` rounds the exact value to p significant digits, half to
        // even, like glibc. %g picks its style from the rounded exponent.
        let e = alloc::format!("{:.*e}", p - 1, v);
        let (mantissa, exponent) = e.split_once('e').unwrap_or((&e, "0"));
        let x: i32 = exponent.parse().unwrap_or(0);
        let negative = mantissa.starts_with('-');
        let digits: alloc::string::String = mantissa.chars().filter(char::is_ascii_digit).collect();
        if negative {
            f.write_str("-")?;
        }
        let p = i32::try_from(p).unwrap_or(i32::MAX);
        if x < -4 || x >= p {
            let d = digits.trim_end_matches('0');
            let (head, tail) = d.split_at(1.min(d.len()));
            f.write_str(if head.is_empty() { "0" } else { head })?;
            if !tail.is_empty() {
                write!(f, ".{tail}")?;
            }
            let sign = if x < 0 { '-' } else { '+' };
            return write!(f, "e{sign}{:02}", x.unsigned_abs());
        }
        // Fixed style with p - 1 - x decimals: the same p digits.
        let (int, frac) = if x >= 0 {
            let split = usize::try_from(x + 1).unwrap_or(0).min(digits.len());
            (
                alloc::string::String::from(&digits[..split]),
                alloc::string::String::from(&digits[split..]),
            )
        } else {
            let zeros = usize::try_from(-x - 1).unwrap_or(0);
            (
                alloc::string::String::from("0"),
                "0".repeat(zeros) + &digits,
            )
        };
        f.write_str(&int)?;
        let frac = frac.trim_end_matches('0');
        if !frac.is_empty() {
            write!(f, ".{frac}")?;
        }
        Ok(())
    }
}

/// Shorthand for [`General`].
pub fn g(v: impl Into<f64>, precision: usize) -> General {
    General(v.into(), precision)
}
