// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
//
// This file is a translation of cgaborator (gbr) v0.1.1, an ANSI C port of
// the Gaborator library (`src/vendored/gbr`). Gaborator is Copyright (C)
// 1992-2023 Andreas Gustafsson (https://gaborator.com/). C port portions
// Copyright (C) 2026 Joren Six. Rust port: Copyright (C) 2026 the olaf-rs
// contributors.
//
// Licensed under the GNU Affero General Public License, version 3 only (not
// under other versions of the AGPL), as Gaborator and gbr are. See
// `src/vendored/gbr/LICENSE` and `src/vendored/gbr/NOTICE`.

//! gbr: the constant-Q (Gabor) analysis behind Olaf's Gabor presets.
//!
//! A port of the parts of gbr that Olaf uses: the scale and kernel math
//! (`gbr_math.c`, `gbr_scale.c`, `gbr_kernel.c`), the analyzer and its plans
//! (`gbr_analyzer.c`), the sliced multirate analysis (`gbr_analyze.c`) and
//! the streaming uniform grid (`gbr_grid.c`). The FFTs are
//! [`crate::pffft::Setup`], as gbr uses Olaf's PFFFT. Every float operation
//! happens in the order and precision of the C code, so the magnitudes are
//! bit-for-bit identical. gbr's resampler, coefficient visitor and Olaf FFT
//! adapter are not used by Olaf and not ported.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    reason = "conversions follow the C code's int, int64_t and double arithmetic"
)]
#![allow(
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::float_cmp,
    clippy::too_many_lines,
    clippy::manual_midpoint,
    reason = "names, exact comparisons and integer averages follow the C code"
)]

mod analyze;
mod analyzer;
mod grid;

pub use analyzer::Analyzer;
pub use grid::{Grid, GridConfig, GridFrame};

/// The math functions gbr calls. With the standard library they are the
/// platform's (glibc on Linux, as the C build), without it `libm`'s, which
/// match the musl-derived ones of C builds for WebAssembly.
pub mod m {
    #[cfg(feature = "std")]
    mod platform {
        extern "C" {
            pub fn erf(x: f64) -> f64;
            pub fn erfc(x: f64) -> f64;
        }
    }

    macro_rules! unary {
        ($($name:ident => $std:ident),* $(,)?) => {$(
            #[inline]
            #[must_use]
            pub fn $name(x: f64) -> f64 {
                #[cfg(feature = "std")]
                let r = x.$std();
                #[cfg(not(feature = "std"))]
                let r = libm::$name(x);
                r
            }
        )*};
    }
    unary!(exp => exp, log => ln, exp2 => exp2, log2 => log2, sqrt => sqrt, ceil => ceil, floor => floor,
           cos => cos, sin => sin, round => round, rint => round_ties_even);

    #[inline]
    #[must_use]
    pub fn erf(x: f64) -> f64 {
        #[cfg(feature = "std")]
        // SAFETY: erf from the C library is a pure function.
        let r = unsafe { platform::erf(x) };
        #[cfg(not(feature = "std"))]
        let r = libm::erf(x);
        r
    }

    #[inline]
    #[must_use]
    pub fn erfc(x: f64) -> f64 {
        #[cfg(feature = "std")]
        // SAFETY: erfc from the C library is a pure function.
        let r = unsafe { platform::erfc(x) };
        #[cfg(not(feature = "std"))]
        let r = libm::erfc(x);
        r
    }

    /// `fmod`: Rust's `%` on floats is the exact C remainder.
    #[inline]
    #[must_use]
    pub fn fmod(a: f64, b: f64) -> f64 {
        a % b
    }

    /// `ldexp`: an exact scaling by a power of two.
    #[inline]
    #[must_use]
    pub fn ldexp(x: f64, e: i32) -> f64 {
        libm::scalbn(x, e)
    }

    /// `sqrtf`, correctly rounded everywhere.
    #[inline]
    #[must_use]
    pub fn sqrtf(x: f32) -> f32 {
        libm::sqrtf(x)
    }
}

const PI: f64 = core::f64::consts::PI;
const SQRT_2: f64 = core::f64::consts::SQRT_2;

/// `gbr_erfc_inv`: the inverse complementary error function, by the secant
/// method.
#[must_use]
pub fn erfc_inv(y: f64) -> f64 {
    if y > 1.0 {
        return -erfc_inv(2.0 - y);
    }
    let guess = m::sqrt(-m::log(y)) - 0.25;
    let mut x0 = guess - 0.02;
    let mut x1 = guess + 0.02;
    let mut x2 = 0.0;
    for _ in 0..10 {
        let d = m::erfc(x1) - m::erfc(x0);
        x2 = x1 - (m::erfc(x1) - y) * (x1 - x0) / d;
        x0 = x1;
        x1 = x2;
        if (x1 - x0).abs() < 1e-6 {
            break;
        }
    }
    x2
}

/// `gbr_norm_gaussian`: a Gaussian with peak 1.
#[must_use]
pub fn norm_gaussian(sd: f64, x: f64) -> f64 {
    m::exp(-(x * x) / (2.0 * sd * sd))
}

/// `gbr_gaussian_edge`: a step convolved with a Gaussian.
#[must_use]
pub fn gaussian_edge(sd: f64, x: f64) -> f64 {
    // C returns 0 below -7 and 1 above 7 before calling erf. Both libm erf
    // implementations (glibc, and musl's in the `libm` crate) already return
    // exactly -1 and 1 past |x| = 6, so the formula gives the same 0 and 1
    // and the shortcuts are left out.
    let erf_arg = x / (sd * SQRT_2);
    (m::erf(erf_arg) + 1.0) * 0.5
}

/// `gbr_sd_t2f` (and `gbr_sd_f2t`, the same formula).
#[must_use]
pub fn sd_t2f(sd: f64) -> f64 {
    1.0 / (2.0 * PI * sd)
}

/// `gbr_gaussian_support`: support each side that keeps the area error
/// below `max_error`.
#[must_use]
pub fn gaussian_support(sd: f64, max_error: f64) -> f64 {
    sd * SQRT_2 * erfc_inv(max_error)
}

/// `gbr_gaussian_support_inv`.
#[must_use]
pub fn gaussian_support_inv(support: f64, max_error: f64) -> f64 {
    support / (SQRT_2 * erfc_inv(max_error))
}

/// `gbr_gaussian_windowed_lowpass_1`.
#[must_use]
pub fn gaussian_windowed_lowpass_1(ff_cutoff: f64, ff_sd: f64, ff: f64) -> f64 {
    gaussian_edge(ff_sd, -ff + ff_cutoff) - gaussian_edge(ff_sd, -ff - ff_cutoff)
}

/// `gbr_eval_kernel`: the analysis kernel of a band at `ff`.
#[must_use]
pub fn eval_kernel(dc: bool, bp_ff: f64, bp_ffsd: f64, ff: f64) -> f64 {
    if dc {
        gaussian_windowed_lowpass_1(bp_ff, bp_ffsd, ff)
    } else {
        norm_gaussian(bp_ffsd, ff - bp_ff)
    }
}

/// `Gbr_Affine`: x -> a x + b.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
}

impl Affine {
    /// `gbr_affine_apply`.
    #[must_use]
    pub fn apply(self, x: f64) -> f64 {
        self.a * x + self.b
    }
    /// `gbr_affine_inverse`.
    #[must_use]
    pub fn inverse(self) -> Affine {
        Affine {
            a: 1.0 / self.a,
            b: -self.b / self.a,
        }
    }
}

/// `Gbr_Log_Fq_Scale`: a logarithmic frequency scale.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scale {
    pub bands_per_octave: f64,
    pub ff_min: f64,
    pub ff_ref: f64,
    pub log2ff_bandpass_band: Affine,
    pub bandpass_band_log2ff: Affine,
    pub n_bandpass_bands_total: i32,
    pub ffref_gbno: i32,
}

/// `sane_fmod`: 0 <= r < b for positive b.
fn sane_fmod(a: f64, b: f64) -> f64 {
    let mut r = m::fmod(a, b);
    if r < 0.0 {
        r += b;
    }
    r
}

impl Scale {
    /// `gbr_log_fq_scale_init`, with frequencies as fractions of the sample
    /// rate. `None` for invalid input.
    #[must_use]
    pub fn new(bands_per_octave: f64, ff_min: f64, ff_ref: f64) -> Option<Scale> {
        if !bands_per_octave.is_finite()
            || !(1.0..=4096.0).contains(&bands_per_octave)
            || !ff_min.is_finite()
            || ff_min < 32.0 * bands_per_octave / f64::from(i32::MAX)
            || ff_min >= 0.5
            || !ff_ref.is_finite()
            || ff_ref <= 0.0
        {
            return None;
        }
        let bsl2 = 1.0 / bands_per_octave;
        let tune_down_log2ff = sane_fmod(-1.0 - m::log2(ff_ref), bsl2);
        let top_band_log2ff = -1.0 - tune_down_log2ff;
        let n_bandpass_bands_total = m::ceil((top_band_log2ff - m::log2(ff_min)) / bsl2) as i32 + 1;
        let ffref_gbno = m::rint((top_band_log2ff - m::log2(ff_ref)) / bsl2) as i32;
        let a = -bands_per_octave;
        let b = a * tune_down_log2ff + a;
        let log2ff_bandpass_band = Affine { a, b };
        Some(Scale {
            bands_per_octave,
            ff_min,
            ff_ref,
            log2ff_bandpass_band,
            bandpass_band_log2ff: log2ff_bandpass_band.inverse(),
            n_bandpass_bands_total,
            ffref_gbno,
        })
    }

    /// `gbr_scale_bandpass_band_ff`: centre frequency of band `gbno`.
    #[must_use]
    pub fn bandpass_band_ff(&self, gbno: f64) -> f64 {
        m::exp2(self.bandpass_band_log2ff.apply(gbno))
    }

    /// `gbr_scale_band_spacing_at`.
    #[must_use]
    pub fn band_spacing_at(&self, ff: f64) -> f64 {
        ff * core::f64::consts::LN_2 / self.bands_per_octave
    }

    /// `gbr_scale_octaves_repeat`: integer resolutions of six or more share
    /// coefficients between octaves.
    #[must_use]
    pub fn octaves_repeat(&self) -> bool {
        self.bands_per_octave == m::floor(self.bands_per_octave) && self.bands_per_octave >= 6.0
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "exact expected values")]
mod tests {
    use super::*;

    #[test]
    fn erfc_inv_inverts_erfc() {
        crate::test_util::time_limited(|| {
            for y in [1e-5, 0.5e-5, 0.4e-5, 0.01, 0.5, 1.5] {
                let x = erfc_inv(y);
                assert!((m::erfc(x) - y).abs() < 1e-6 * y.max(1e-3), "{y}");
            }
            assert!(erfc_inv(1.5) < 0.0);
            // gbr_erfc_inv(1.0), printed by C.
            assert_eq!(erfc_inv(1.0).to_bits(), 0xbc9d_de6d_e800_0000);
        });
    }

    #[test]
    fn edges_saturate() {
        crate::test_util::time_limited(|| {
            assert_eq!(gaussian_edge(1.0, -20.0), 0.0);
            assert_eq!(gaussian_edge(1.0, 20.0), 1.0);
            assert_eq!(gaussian_edge(1.0, 0.0), 0.5);
            for x in [6.0, 7.0, 7.5, 1e3, f64::INFINITY] {
                assert_eq!(gaussian_edge(core::f64::consts::FRAC_1_SQRT_2, x), 1.0);
                assert_eq!(gaussian_edge(core::f64::consts::FRAC_1_SQRT_2, -x), 0.0);
            }
            assert!(gaussian_edge(1.0, 3.0) < 1.0 && gaussian_edge(1.0, 3.0) > 0.998);
            assert!(gaussian_edge(1.0, -3.0) > 0.0 && gaussian_edge(1.0, -3.0) < 0.002);
        });
    }

    #[test]
    fn kernels() {
        crate::test_util::time_limited(|| {
            assert_eq!(eval_kernel(false, 0.1, 0.01, 0.1), 1.0);
            assert!((eval_kernel(true, 0.1, 0.01, 0.0) - 1.0).abs() < 1e-9);
            assert!(eval_kernel(true, 0.1, 0.01, 0.2) < 1e-9);
            assert_eq!(sane_fmod(-0.25, 1.0), 0.75);
            assert_eq!(sane_fmod(0.25, 1.0), 0.25);
        });
    }

    #[test]
    fn scale_matches_c() {
        crate::test_util::time_limited(|| {
            // gbr_log_fq_scale_init(24, 100/16000, 440/16000), printed by C.
            let s = Scale::new(24.0, 100.0 / 16000.0, 440.0 / 16000.0).unwrap();
            assert_eq!(s.n_bandpass_bands_total, 153);
            assert_eq!(s.ffref_gbno, 100);
            assert!((s.bandpass_band_ff(f64::from(s.ffref_gbno)) * 16000.0 - 440.0).abs() < 1e-9);
            assert!(s.octaves_repeat());
            assert!(!Scale::new(5.5, 0.01, 0.1).unwrap().octaves_repeat());
            assert!(!Scale::new(5.0, 0.01, 0.1).unwrap().octaves_repeat());
            for bad in [
                (0.5, 0.01, 0.1),
                (4097.0, 0.01, 0.1),
                (24.0, 0.5, 0.1),
                (24.0, 0.01, 0.0),
                (24.0, 1e-9, 0.1),
                (f64::NAN, 0.01, 0.1),
                (24.0, f64::INFINITY, 0.1),
                (24.0, 0.01, f64::NAN),
            ] {
                assert!(Scale::new(bad.0, bad.1, bad.2).is_none(), "{bad:?}");
            }
        });
    }
}
