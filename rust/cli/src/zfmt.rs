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

//! Number formatting as Zig's `std.fmt` prints floats with `{d}` and
//! `{d:.N}`: the shortest digits that read back as the same value, never in
//! exponent form; with a precision, those digits rounded half up.

/// `{d}`: the shortest round-trip decimal. Rust's `Display` for floats gives
/// the same digits.
pub fn shortest(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    format!("{v}")
}

/// `{d}` for an `f32`: the shortest digits that read back as the same f32.
pub fn shortest32(v: f32) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    format!("{v}")
}

/// `{d:.N}`: the shortest digits of `v`, rounded half up to `precision`
/// decimals.
pub fn fixed(v: f64, precision: usize) -> String {
    if !v.is_finite() {
        return shortest(v);
    }
    fixed_from(&format!("{:e}", v.abs()), v.is_sign_negative(), precision)
}

/// `{d:.N}` of an `f32`: its own shortest digits, rounded half up.
pub fn fixed32(v: f32, precision: usize) -> String {
    if !v.is_finite() {
        return shortest32(v);
    }
    fixed_from(&format!("{:e}", v.abs()), v.is_sign_negative(), precision)
}

/// `sci` is the shortest scientific form of the magnitude ("1.25e3").
fn fixed_from(sci: &str, negative: bool, precision: usize) -> String {
    let (mantissa, exp) = sci.split_once('e').expect("exponent");
    let exp: i32 = exp.parse().expect("exponent digits");
    let mut digits: Vec<u8> = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|d| d - b'0')
        .collect();
    let mut point = exp + 1; // digits before the decimal point
    if digits.iter().all(|&d| d == 0) {
        digits = vec![0];
        point = 1;
    }
    // Keep `point + precision` digits; round the rest half up.
    let keep = point + precision as i32;
    if keep < 0 {
        digits = vec![0];
        point = 1;
    } else {
        let keep = keep as usize;
        if digits.len() > keep {
            let up = digits[keep] >= 5;
            digits.truncate(keep);
            if up {
                let mut i = keep;
                loop {
                    if i == 0 {
                        digits.insert(0, 1);
                        point += 1;
                        break;
                    }
                    i -= 1;
                    if digits[i] == 9 {
                        digits[i] = 0;
                    } else {
                        digits[i] += 1;
                        break;
                    }
                }
            }
            if digits.is_empty() {
                digits = vec![0];
                point = 1;
            }
        }
    }
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    let digit = |i: i32| -> char {
        if i >= 0 && (i as usize) < digits.len() {
            (b'0' + digits[i as usize]) as char
        } else {
            '0'
        }
    };
    if point <= 0 {
        out.push('0');
    } else {
        for i in 0..point {
            out.push(digit(i));
        }
    }
    if precision > 0 {
        out.push('.');
        for i in 0..precision as i32 {
            out.push(digit(point + i));
        }
    }
    out
}

/// `std.fmt.parseFloat(f64, s)` for the decimal numbers JSON holds: both
/// round to nearest.
pub fn parse_float(s: &str) -> Option<f64> {
    s.parse::<f64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_zig() {
        // Values printed by Zig 0.17.1 with {d} {d:.1} {d:.2} {d:.0}.
        let cases: &[(f64, &str, &str, &str, &str)] = &[
            (0.25, "0.25", "0.3", "0.25", "0"),
            (0.35, "0.35", "0.4", "0.35", "0"),
            (2.5, "2.5", "2.5", "2.50", "3"),
            (0.125, "0.125", "0.1", "0.13", "0"),
            (
                1e21,
                "1000000000000000000000",
                "1000000000000000000000.0",
                "1000000000000000000000.00",
                "1000000000000000000000",
            ),
            (1e-7, "0.0000001", "0.0", "0.00", "0"),
            (
                123456789.125,
                "123456789.125",
                "123456789.1",
                "123456789.13",
                "123456789",
            ),
            (0.05, "0.05", "0.1", "0.05", "0"),
            (1.45, "1.45", "1.5", "1.45", "1"),
            (2.675, "2.675", "2.7", "2.68", "3"),
        ];
        for &(v, d, d1, d2, d0) in cases {
            assert_eq!(shortest(v), d);
            assert_eq!(fixed(v, 1), d1, "{v}");
            assert_eq!(fixed(v, 2), d2, "{v}");
            assert_eq!(fixed(v, 0), d0, "{v}");
        }
        assert_eq!(fixed(9.96, 1), "10.0");
        assert_eq!(fixed(-0.04, 1), "-0.0");
        assert_eq!(fixed(-0.06, 0), "-0");
        assert_eq!(fixed(99.95, 1), "100.0");
        assert_eq!(fixed(0.0005, 3), "0.001");
        assert_eq!(fixed(0.999, 2), "1.00");
        assert_eq!(fixed(0.0, 3), "0.000");
        assert_eq!(shortest32(0.001), "0.001");
        assert_eq!(shortest32(0.00001), "0.00001");
        assert_eq!(
            shortest32(3.4028235e38),
            "340282350000000000000000000000000000000"
        );
    }
}
