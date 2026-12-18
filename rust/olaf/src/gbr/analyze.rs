// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
//
// This file is a translation of cgaborator (gbr) v0.1.1 (`gbr_analyze.c`,
// `gbr_vector.c`, `gbr_fft.c`). Gaborator: Copyright (C) 1992-2023 Andreas
// Gustafsson. C port portions Copyright (C) 2026 Joren Six. Rust port:
// Copyright (C) 2026 the olaf-rs contributors. Licensed under the GNU Affero
// General Public License, version 3 only. See `src/vendored/gbr/LICENSE`.

//! `gbr_analyzer_analyze`: sliced, multirate analysis into dense
//! coefficient rows.

use alloc::{vec, vec::Vec};

use super::{m, Analyzer};
use crate::pffft::{Direction, Setup};

#[cfg(test)]
mod cases;

/// `Gbr_Band_Coefs`: interleaved complex coefficients for indices
/// `lo..hi`.
#[derive(Default)]
struct BandCoefs {
    lo: i64,
    hi: i64,
    data: Vec<f32>,
}

/// `Gbr_Coefs`: every band's coefficients, and per coefficient octave the
/// union of the slices any of its bands touched.
pub(crate) struct Coefs {
    bands: Vec<BandCoefs>,
    band_oct: Vec<i32>,
    slice_len: i64,
    oct_lo: Vec<i64>,
    oct_hi: Vec<i64>,
}

fn slice_floor(i: i64, len: i64) -> i64 {
    let mut q = i / len;
    if i < 0 && i % len != 0 {
        q -= 1;
    }
    q * len
}

fn slice_ceil(i: i64, len: i64) -> i64 {
    slice_floor(i + len - 1, len)
}

impl BandCoefs {
    /// `reserve_band`: grow to cover `i0..i1`, leaving zeroed room in the
    /// direction of growth.
    fn reserve(&mut self, i0: i64, i1: i64) {
        let has = !self.data.is_empty();
        if has && i0 >= self.lo && i1 <= self.hi {
            return;
        }
        let mut lo = if has && self.lo < i0 { self.lo } else { i0 };
        let mut hi = if has && self.hi > i1 { self.hi } else { i1 };
        let count = hi - lo;
        let capacity = self.hi - self.lo;
        if count < capacity * 2 {
            let spare = 2 * capacity - count;
            if lo < self.lo {
                lo -= spare;
            } else {
                hi += spare;
            }
        }
        let mut data = vec![0f32; 2 * (hi - lo) as usize];
        if has {
            let at = 2 * (self.lo - lo) as usize;
            data[at..at + self.data.len()].copy_from_slice(&self.data);
        }
        self.data = data;
        self.lo = lo;
        self.hi = hi;
    }
}

impl Coefs {
    /// `gbr_coefs_new`.
    pub(crate) fn new(a: &Analyzer) -> Coefs {
        let n_oct = a.cmeta_n_octaves as usize;
        Coefs {
            bands: (0..a.n_bands_total).map(|_| BandCoefs::default()).collect(),
            band_oct: a.cmeta_band_oct.clone(),
            slice_len: 1 << a.cmeta_slice_len_log2,
            oct_lo: vec![i64::MAX; n_oct],
            oct_hi: vec![i64::MIN; n_oct],
        }
    }

    /// `coefs_add`: accumulate `buf` (interleaved complex) at `i0..i1`.
    fn add(&mut self, gbno: i32, i0: i64, i1: i64, buf: &[f32]) {
        if i1 <= i0 {
            return;
        }
        let b = &mut self.bands[gbno as usize];
        b.reserve(i0, i1);
        let oct = self.band_oct[gbno as usize] as usize;
        self.oct_lo[oct] = self.oct_lo[oct].min(slice_floor(i0, self.slice_len));
        self.oct_hi[oct] = self.oct_hi[oct].max(slice_ceil(i1, self.slice_len));
        let at = 2 * (i0 - b.lo) as usize;
        let n = 2 * (i1 - i0) as usize;
        for (d, s) in b.data[at..at + n].iter_mut().zip(&buf[..n]) {
            *d += *s;
        }
    }

    /// `gbr_coefs_band_magnitudes` for one index: zero outside the stored
    /// slices.
    pub(crate) fn magnitude(&self, gbno: i32, ci: i64) -> f32 {
        let b = &self.bands[gbno as usize];
        let oct = self.band_oct[gbno as usize] as usize;
        let (lo, hi) = (self.oct_lo[oct], self.oct_hi[oct]);
        if lo <= hi && ci >= lo && ci < hi && ci >= b.lo && ci < b.hi {
            let at = 2 * (ci - b.lo) as usize;
            let (re, im) = (b.data[at], b.data[at + 1]);
            m::sqrtf(re * re + im * im)
        } else {
            0.0
        }
    }
}

/// Scratch buffers (`Gbr_Buffers`).
struct Buffers {
    slice: Vec<f32>,
    spectrum: Vec<f32>,
    tmp: Vec<f32>,
    band: Vec<f32>,
    coefbuf: Vec<f32>,
    ddata: Vec<f32>,
    packed: Vec<f32>,
}

/// `gbr_rfft_forward`: PFFFT packs the Nyquist bin into `out[1]`; gbr moves
/// it to `out[n]` and zeroes both imaginary parts.
fn rfft_forward(f: &mut Setup, input: &[f32], out: &mut [f32]) {
    let n = f.size();
    f.transform_ordered(input, out, Direction::Forward);
    let nyquist = out[1];
    out[1] = 0.0;
    out[n] = nyquist;
    out[n + 1] = 0.0;
}

/// `gbr_rfft_inverse`: the reverse repacking, then an unnormalised inverse.
fn rfft_inverse(f: &mut Setup, input: &[f32], packed: &mut [f32], out: &mut [f32]) {
    let n = f.size();
    packed[..n].copy_from_slice(&input[..n]);
    packed[1] = input[n];
    f.transform_ordered(&packed[..n], out, Direction::Backward);
}

/// `get_real_spectrum_coef`: bin `i` of a real spectrum, conjugated above
/// Nyquist.
fn real_spectrum_coef(coefs: &[f32], i: i32, fftsize: u32) -> (f32, f32) {
    let mut i = i & (fftsize as i32 - 1);
    let neg = i > (fftsize >> 1) as i32;
    if neg {
        i = fftsize as i32 - i;
    }
    let i = i as usize;
    (
        coefs[2 * i],
        if neg {
            -coefs[2 * i + 1]
        } else {
            coefs[2 * i + 1]
        },
    )
}

/// `choose_plan`.
fn choose_plan(a: &Analyzer, size: i64, fat_size: u32) -> usize {
    let n = a.plans.len();
    let mut i = 0;
    while i < n - 1 && a.plans[i].fftsize < 1 + 2 * fat_size {
        i += 1;
    }
    let mut n_big = 0;
    while i < n - 1 && n_big < 2 && i64::from(a.plans[i].fftsize) < size + 2 * i64::from(fat_size) {
        i += 1;
        n_big += 1;
    }
    i
}

impl Analyzer {
    /// `process_spectrum`: every band of octave `oct` from one slice
    /// spectrum.
    #[allow(clippy::too_many_arguments, reason = "the C function's state")]
    fn process_spectrum(
        &mut self,
        bufs: &mut Buffers,
        oct: i32,
        pno: usize,
        buf_t0: i64,
        t0: i64,
        t1: i64,
        out: &mut Coefs,
    ) {
        let zone = self.octaves[oct as usize].zone;
        let n_bands_above = self.octaves[oct as usize].n_bands_above;
        let fftsize = self.plans[pno].fftsize;
        for obno in 0..self.zones[zone].bandparams.len() {
            let bp = &self.zones[zone].bandparams[obno];
            let bpl = &bp.plans[pno];
            let sftsize = bpl.sftsize as usize;
            let start = bpl.fq_offset_int;
            let end = start + sftsize as i32;
            let tmp = &mut bufs.tmp[..2 * sftsize];
            if start >= 0 && end < (fftsize >> 1) as i32 + 1 {
                let s = &bufs.spectrum[2 * start as usize..];
                for (i, &k) in bpl.kernel.iter().enumerate() {
                    tmp[2 * i] = s[2 * i] * k;
                    tmp[2 * i + 1] = s[2 * i + 1] * k;
                }
            } else {
                for (i, &k) in bpl.kernel.iter().enumerate() {
                    let (re, im) = real_spectrum_coef(&bufs.spectrum, start + i as i32, fftsize);
                    tmp[2 * i] = re * k;
                    tmp[2 * i + 1] = im * k;
                }
            }
            let (step, time_support) = (bp.step_log2, bp.time_support);
            let fft = &mut self.ffts[bpl.sft].1;
            fft.transform_ordered(tmp, &mut bufs.band[..2 * sftsize], Direction::Backward);
            let bp = &self.zones[zone].bandparams[obno];
            let bpl = &bp.plans[pno];
            for i in 0..sftsize {
                let (ar, ai) = (bufs.band[2 * i], bufs.band[2 * i + 1]);
                let (br, bi) = (bpl.shift_kernel[2 * i], bpl.shift_kernel[2 * i + 1]);
                bufs.coefbuf[2 * i] = ar * br - ai * bi;
                bufs.coefbuf[2 * i + 1] = ar * bi + ai * br;
            }
            let ii = buf_t0 >> step;
            let support = m::ceil(time_support) as i64;
            let ii0 = ((t0 - support) >> step).max(ii);
            let ii1 = (((t1 + support) >> step) + 1).min(ii + sftsize as i64);
            if ii1 > ii0 {
                let at = 2 * (ii0 - ii) as usize;
                out.add(obno as i32 + n_bands_above, ii0, ii1, &bufs.coefbuf[at..]);
            }
        }
    }

    /// `analyze_sliced`: octave `oct` of `signal`, which holds the samples
    /// `t0..t1`, then the decimated signal one octave down.
    #[allow(clippy::too_many_arguments, reason = "the C function's state")]
    fn analyze_sliced(
        &mut self,
        bufs: &mut Buffers,
        oct: i32,
        signal: &[f32],
        t0: i64,
        t1: i64,
        included_ds_support: f64,
        out: &mut Coefs,
    ) {
        let fat_size = self.fat_size(oct);
        let pno = choose_plan(self, t1 - t0, fat_size as u32);
        let fftsize = self.plans[pno].fftsize as usize;
        let fat = fat_size as usize;
        let filet_size = fftsize - 2 * fat;
        let mut slice_t0_noalign = t0;
        let mut slice_t0 = t0 & !(self.align(oct) - 1);
        let n_slices = ((t1 - slice_t0) + (filet_size as i64 - 1)) / filet_size as i64;
        let ds_full_support = m::ceil(self.ds.time_support) as i64;
        let ds_trimmed_support = m::ceil(self.ds.time_support - included_ds_support) as i64;
        let dst0a = (t0 >> 1) - ds_trimmed_support;
        let dst1a = (t1 >> 1) + 1 + ds_trimmed_support;
        let dsbuf_len = dst1a - dst0a;
        let recurse = oct + 1 < self.n_octaves;
        let mut dsbuf = if recurse {
            vec![0f32; dsbuf_len as usize]
        } else {
            Vec::new()
        };
        bufs.slice[..fat].fill(0.0);
        bufs.slice[fftsize - fat..fftsize].fill(0.0);
        for _ in 0..n_slices {
            if slice_t0 >= t1 {
                break;
            }
            let slice_t1 = (slice_t0 + filet_size as i64).min(t1);
            // copy_overlapping_zerofill: signal index k - (t0 - slice_t0).
            let (i0, i1) = (t0 - slice_t0, t1 - slice_t0);
            let dst = &mut bufs.slice[fat..fat + filet_size];
            let begin = i0.max(0);
            let end = (filet_size as i64).min(i1);
            if end <= begin {
                dst.fill(0.0);
            } else {
                dst[..begin as usize].fill(0.0);
                dst[begin as usize..end as usize]
                    .copy_from_slice(&signal[(begin - i0) as usize..(end - i0) as usize]);
                dst[end as usize..].fill(0.0);
            }
            let rft = self.plans[pno].rft;
            rfft_forward(
                &mut self.rffts[rft].1,
                &bufs.slice[..fftsize],
                &mut bufs.spectrum,
            );
            self.process_spectrum(bufs, oct, pno, slice_t0 - fat as i64, t0, t1, out);
            if recurse {
                let plan = &self.plans[pno];
                let ds_sftsize = plan.ds_sftsize as usize;
                let half = ds_sftsize >> 1;
                let mut ii0 = (slice_t0_noalign >> 1) - ds_full_support;
                let mut ii1 = (slice_t1 >> 1) + 1 + ds_full_support;
                let ddata_idx = (slice_t0 - fat as i64) >> 1;
                ii0 = ii0.max(ddata_idx).max(dst0a);
                ii1 = ii1
                    .min(ddata_idx + ds_sftsize as i64)
                    .min(dst0a + dsbuf_len);
                for i in 0..half {
                    let k = plan.ds_kernel[half + i];
                    bufs.tmp[2 * i] = bufs.spectrum[2 * i] * k;
                    bufs.tmp[2 * i + 1] = bufs.spectrum[2 * i + 1] * k;
                }
                bufs.tmp[2 * half] = 0.0;
                bufs.tmp[2 * half + 1] = 0.0;
                let rsft = plan.ds_rsft;
                rfft_inverse(
                    &mut self.rffts[rsft].1,
                    &bufs.tmp,
                    &mut bufs.packed,
                    &mut bufs.ddata[..ds_sftsize],
                );
                for ii in ii0..ii1 {
                    dsbuf[(ii - dst0a) as usize] += bufs.ddata[(ii - ddata_idx) as usize];
                }
            }
            slice_t0 = slice_t1;
            slice_t0_noalign = slice_t0;
        }
        if recurse {
            let support = self.ds.time_support / 2.0;
            self.analyze_sliced(bufs, oct + 1, &dsbuf, dst0a, dst1a, support, out);
        }
    }

    /// `gbr_analyzer_analyze`: analyze `signal`, the samples `t0..t1`,
    /// accumulating into `out`. `false` for an invalid range.
    pub(crate) fn analyze(&mut self, signal: &[f32], t0: i64, t1: i64, out: &mut Coefs) -> bool {
        if t1 < t0 || signal.len() < (t1 - t0) as usize {
            return false;
        }
        if t0 == t1 {
            return true;
        }
        let fmax = i64::from(self.fftsize_max);
        if t0 < i64::MIN + fmax || t1 > i64::MAX - fmax {
            return false;
        }
        let (f, s) = (self.fftsize_max as usize, self.sftsize_max as usize);
        let mut bufs = Buffers {
            slice: vec![0.0; f],
            spectrum: vec![0.0; 2 * f],
            tmp: vec![0.0; 2 * s],
            band: vec![0.0; 2 * s],
            coefbuf: vec![0.0; 2 * s],
            ddata: vec![0.0; 2 * f],
            packed: vec![0.0; f],
        };
        self.analyze_sliced(&mut bufs, 0, signal, t0, t1, 0.0, out);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_round_toward_negative_infinity() {
        crate::test_util::time_limited(|| {
            assert_eq!(slice_floor(0, 256), 0);
            assert_eq!(slice_floor(255, 256), 0);
            assert_eq!(slice_floor(256, 256), 256);
            assert_eq!(slice_floor(-1, 256), -256);
            assert_eq!(slice_floor(-256, 256), -256);
            assert_eq!(slice_ceil(1, 256), 256);
            assert_eq!(slice_ceil(256, 256), 256);
            assert_eq!(slice_ceil(-255, 256), 0);
        });
    }

    #[test]
    fn real_spectrum_mirrors_above_nyquist() {
        crate::test_util::time_limited(|| {
            let c = [1.0, 0.0, 2.0, 3.0, 4.0, 5.0, 6.0, 0.0];
            assert_eq!(real_spectrum_coef(&c, 1, 6), (2.0, 3.0));
            assert_eq!(real_spectrum_coef(&c, 3, 8), (6.0, 0.0));
            assert_eq!(real_spectrum_coef(&c, 5, 8), (6.0, -0.0));
            assert_eq!(real_spectrum_coef(&c, 7, 8), (2.0, -3.0));
            assert_eq!(real_spectrum_coef(&c, -1, 8), (2.0, -3.0));
        });
    }

    #[test]
    fn bands_grow_and_keep_their_values() {
        crate::test_util::time_limited(|| {
            let mut b = BandCoefs::default();
            b.reserve(10, 12);
            assert_eq!((b.lo, b.hi), (10, 12));
            b.data[0] = 1.0;
            b.reserve(12, 13);
            assert_eq!((b.lo, b.hi), (10, 14));
            b.reserve(8, 9);
            assert_eq!((b.lo, b.hi), (6, 14));
            assert_eq!(b.data[2 * 4], 1.0);
            b.reserve(7, 13);
            assert_eq!((b.lo, b.hi), (6, 14));
            b.reserve(5, 13);
            assert_eq!((b.lo, b.hi), (-2, 14));
            assert_eq!(b.data[2 * 12], 1.0);
        });
    }
}
