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

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    #[allow(
        clippy::unreadable_literal,
        clippy::excessive_precision,
        reason = "printf test values"
    )]
    fn general_matches_glibc() {
        crate::test_util::time_limited(|| {
            // printf("%.9g %.17g %.1g %.6g") from glibc.
            let cases: [(f64, &str); 21] = [
                (0.0, "0 0 0 0"),
                (-0.0, "-0 -0 -0 -0"),
                (1.0, "1 1 1 1"),
                (0.0001, "0.0001 0.0001 0.0001 0.0001"),
                (0.00001, "1e-05 1.0000000000000001e-05 1e-05 1e-05"),
                (123456789.0, "123456789 123456789 1e+08 1.23457e+08"),
                (1234567890.0, "1.23456789e+09 1234567890 1e+09 1.23457e+09"),
                (1e17, "1e+17 1e+17 1e+17 1e+17"),
                (1e16, "1e+16 10000000000000000 1e+16 1e+16"),
                (0.5, "0.5 0.5 0.5 0.5"),
                (9.9999999995, "10 9.9999999995 1e+01 10"),
                (999999999.5, "1e+09 999999999.5 1e+09 1e+09"),
                (1e-300, "1e-300 1e-300 1e-300 1e-300"),
                (
                    5e-324,
                    "4.94065646e-324 4.9406564584124654e-324 5e-324 4.94066e-324",
                ),
                (
                    1.7976931348623157e308,
                    "1.79769313e+308 1.7976931348623157e+308 2e+308 1.79769e+308",
                ),
                (440.0, "440 440 4e+02 440"),
                (100.000000001, "100 100.000000001 1e+02 100"),
                (
                    -6.9670333337727328e+194,
                    "-6.96703333e+194 -6.9670333337727328e+194 -7e+194 -6.96703e+194",
                ),
                (
                    2.4876173169985361e-12,
                    "2.48761732e-12 2.4876173169985361e-12 2e-12 2.48762e-12",
                ),
                (71991.7890625, "71991.7891 71991.7890625 7e+04 71991.8"),
                (
                    -0.00014046857540961355,
                    "-0.000140468575 -0.00014046857540961355 -0.0001 -0.000140469",
                ),
            ];
            for (v, expected) in cases {
                assert_eq!(
                    format!("{} {} {} {}", g(v, 9), g(v, 17), g(v, 1), g(v, 6)),
                    expected,
                    "{v:e}"
                );
            }
            assert_eq!(
                format!(
                    "{} {} {}",
                    g(f64::INFINITY, 9),
                    g(f64::NEG_INFINITY, 9),
                    g(f64::NAN, 9)
                ),
                "inf -inf nan"
            );
            assert_eq!(format!("{}", g(0.5, 0)), "0.5", "precision 0 counts as 1");
        });
    }
}
