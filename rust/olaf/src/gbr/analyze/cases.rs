// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
//
// Rust port: Copyright (C) 2026 the olaf-rs contributors. Licensed under the
// GNU Affero General Public License, version 3 only. See
// `src/vendored/gbr/LICENSE`.

//! Randomized analyzer cases recorded from C by
//! `rust/bench/gabor/analyze_cases.c` (see `record_gabor_cases.sh`). This runs
//! the same generator and compares a hash of each case's output. Unlike the
//! grid cases these call the analyzer directly: unaligned and negative start
//! times, several analyses into one coefficient set, the lowpass band and
//! reads outside the analyzed range.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    reason = "mirrors the C generator's integer arithmetic"
)]

use super::*;
use crate::gbr::Scale;
use std::fmt::Write as _;

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

const FNV: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv(mut h: u64, v: u64) -> u64 {
    for i in 0..8 {
        h = (h ^ ((v >> (8 * i)) & 255)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn fnv_bytes(data: &[u8]) -> u64 {
    data.iter().fold(FNV, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

const BANDS: [f64; 9] = [1.0, 2.0, 3.0, 6.0, 7.5, 12.0, 17.0, 24.0, 48.0];
const REFS: [f64; 5] = [0.25, 0.125, 0.5, 0.0275, 0.0625];

fn case(c: u32, s: &mut [f32]) -> String {
    let mut r = Rng(0x85eb_ca6b ^ c.wrapping_mul(104_729).wrapping_add(7));
    let mut out = String::new();
    let bpo = BANDS[r.below(9) as usize];
    let ff_min = match r.below(8) {
        0 => 0.49,
        1 => 0.25,
        _ => f64::from(1 + r.below(300)) / 2000.0,
    };
    let rk = r.below(7);
    let ff_ref = match rk {
        0..5 => REFS[rk as usize],
        5 => ff_min,
        _ => f64::from(1 + r.below(1000)) / 2000.0,
    };
    writeln!(
        out,
        "case {c} bpo {:x} ffmin {:x} ffref {:x}",
        bpo.to_bits(),
        ff_min.to_bits(),
        ff_ref.to_bits()
    )
    .unwrap();
    let Some(scale) = Scale::new(bpo, ff_min, ff_ref) else {
        out.push_str("invalid scale\n");
        return out;
    };
    let Some(mut a) = Analyzer::new(&scale) else {
        out.push_str("invalid analyzer\n");
        return out;
    };
    assert_eq!(
        a.scale().n_bandpass_bands_total,
        scale.n_bandpass_bands_total
    );
    writeln!(
        out,
        "bands {} {} octaves {}",
        a.n_bandpass_bands(),
        a.n_bands_total,
        a.n_octaves
    )
    .unwrap();
    for o in 0..a.n_octaves {
        write!(out, "{} {} ", a.fat_size(o), a.align(o)).unwrap();
    }
    out.push('\n');
    let mut coefs = Coefs::new(&a);
    let (mut tmin, mut tmax, mut any) = (0i64, 0i64, false);
    let calls = 1 + r.below(3);
    for _ in 0..calls {
        let mut t0 = match r.below(10) {
            0 => 0,
            1 => -i64::from(r.below(4)) * 4096,
            _ => i64::from(r.below(100_000)) - 50000,
        };
        let mut len = match r.below(10) {
            0 => 0,
            1 => -1 - i64::from(r.below(5)),
            2 => 1 + i64::from(r.below(64)),
            // A length that exactly fills an FFT plan with its padding.
            3 => ((1i64 << (8 + r.below(8))) - 2 * i64::from(a.fat_size(0))).max(1),
            _ => 1 + i64::from(r.below(40000)),
        };
        if r.below(20) == 0 {
            t0 = i64::MIN + i64::from(r.below(4));
        }
        if t0 < -100_000 && len < 0 {
            len = -len;
        }
        if r.below(20) == 0 {
            len = 1 + i64::from(r.below(64));
            t0 = i64::MAX - len - i64::from(r.below(4));
        }
        let n = len.max(0) as usize;
        for v in &mut s[..n] {
            *v = if r.below(8) == 0 {
                0.0
            } else {
                (r.below(65536) as i32 - 32768) as f32 / 32768.0
            };
        }
        let ok = a.analyze(&s[..n], t0, t0 + len, &mut coefs);
        writeln!(out, "analyze {t0} {len} {}", i32::from(ok)).unwrap();
        if ok && len > 0 && t0 > -100_000 && t0 < 100_000 {
            if !any || t0 < tmin {
                tmin = t0;
            }
            if !any || t0 + len > tmax {
                tmax = t0 + len;
            }
            any = true;
        }
    }
    let mut h = FNV;
    for b in 0..a.n_bands_total {
        let step = a.band_step_log2(b);
        let (i0, i1) = if any {
            ((tmin >> step) - 70, (tmax >> step) + 70)
        } else {
            (-10, 10)
        };
        let (mut m, mut nz) = (FNV, 0);
        for i in i0..i1 {
            let v = coefs.magnitude(b, i).to_bits();
            m = fnv(m, u64::from(v));
            nz += i64::from(v != 0);
        }
        writeln!(out, "b {b} {step} {i0} {i1} {nz} {m:016x}").unwrap();
        h = fnv(h, m);
    }
    writeln!(out, "end {h:016x}").unwrap();
    out
}

fn check(first: u32) {
    crate::test_util::time_limited_to(60, move || {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../gabor-cases/analyze.txt");
        let expected = std::fs::read_to_string(path).unwrap();
        let lines: Vec<&str> = expected.lines().collect();
        assert_eq!(lines.len(), 60);
        let mut s = vec![0.0f32; 40000];
        for c in first..first + 20 {
            let got = case(c, &mut s);
            let line = format!(
                "{:016x} {}",
                fnv_bytes(got.as_bytes()),
                got.lines().next().unwrap()
            );
            assert_eq!(line, lines[c as usize], "\n{got}");
        }
    });
}

#[test]
fn randomized_analyses_0_to_19_match_c() {
    check(0);
}

#[test]
fn randomized_analyses_20_to_39_match_c() {
    check(20);
}

#[test]
fn randomized_analyses_40_to_59_match_c() {
    check(40);
}
