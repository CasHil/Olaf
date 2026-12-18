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
