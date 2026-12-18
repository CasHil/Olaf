// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
//
// Rust port: Copyright (C) 2026 the olaf-rs contributors. Licensed under the
// GNU Affero General Public License, version 3 only. See
// `src/vendored/gbr/LICENSE`.

//! Randomized grid cases recorded from C by `rust/bench/gabor/grid_cases.c`
//! (see `record_gabor_cases.sh`). This runs the same generator and compares
//! a hash of each case's output: scales, sample rates, hops, lengths and
//! feed patterns that the Olaf presets don't reach.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    reason = "mirrors the C generator's integer arithmetic"
)]

use super::*;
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

/// `signal` in the C generator: silence, noise, saws and clicks.
fn signal(r: &mut Rng, s: &mut [f32]) {
    let len = s.len() as i64;
    let mut t = 0i64;
    while t < len {
        let n = (1 + i64::from(r.below(12000))).min(len - t);
        let kind = r.below(5);
        let gain = (1 + r.below(1000)) as f32 / 1000.0;
        let period = 2 + r.below(400) as i64;
        for i in 0..n {
            let saw = ((t + i) % period) as f32 * 2.0 / period as f32 - 1.0;
            let v = match kind {
                1 => (r.below(65536) as i32 - 32768) as f32 / 32768.0,
                2 => saw,
                3 => f32::from(u8::from((t + i) % period == 0)),
                4 => saw + (r.below(256) as i32 - 128) as f32 / 512.0,
                _ => 0.0,
            };
            s[(t + i) as usize] = v * gain;
        }
        t += n;
    }
}

const RATES: [f64; 5] = [8000.0, 16000.0, 22050.0, 44100.0, 1000.5];
const BANDS: [f64; 13] = [
    1.0, 2.0, 3.0, 6.0, 12.0, 17.0, 24.0, 48.0, 7.5, 36.0, 0.0, -2.0, 0.5,
];
const HOPS: [i32; 11] = [64, 128, 256, 300, 1024, 37, 4096, 512, 16, 0, -5];

fn drain(g: &mut Grid, out: &mut String, h: &mut u64, frames: &mut i64) {
    while let Some(f) = g.next() {
        let m = f
            .mags
            .iter()
            .fold(FNV, |m, v| fnv(m, u64::from(v.to_bits())));
        writeln!(out, "f {} {} {m:016x}", f.frame_index, f.sample_time).unwrap();
        *h = fnv(*h, m);
        *frames += 1;
    }
}

fn case(c: u32) -> String {
    let mut r = Rng(0x9e37_79b9 ^ c.wrapping_mul(7919).wrapping_add(1));
    let mut out = String::new();
    let sample_rate = RATES[r.below(5) as usize];
    let bands_per_octave = if r.below(8) == 0 {
        BANDS[10 + r.below(3) as usize]
    } else {
        BANDS[r.below(10) as usize]
    };
    let f_min = match r.below(16) {
        0 => sample_rate * 0.5,
        1 => sample_rate * 0.49,
        2 => sample_rate * 0.25,
        3 => f64::from(1 + r.below(40)),
        _ => sample_rate * f64::from(1 + r.below(300)) / 2000.0,
    };
    let f_ref = match r.below(4) {
        0 => 440.0,
        1 => f_min,
        2 => sample_rate * 0.3,
        _ => f64::from(50 + r.below(5000)),
    };
    let hop_samples = if r.below(10) == 0 {
        HOPS[9 + r.below(2) as usize]
    } else {
        HOPS[r.below(9) as usize]
    };
    let len = match r.below(6) {
        0 => i64::from(r.below(3)),
        1 => i64::from(r.below(2000)),
        _ => 16000 + i64::from(r.below(60000)),
    };
    writeln!(
        out,
        "case {c} sr {:x} bpo {:x} fmin {:x} fref {:x} hop {hop_samples} len {len}",
        sample_rate.to_bits(),
        bands_per_octave.to_bits(),
        f_min.to_bits(),
        f_ref.to_bits()
    )
    .unwrap();
    let cfg = GridConfig {
        sample_rate,
        bands_per_octave,
        f_min,
        f_ref,
        hop_samples,
    };
    let Some(mut g) = Grid::new(&cfg) else {
        out.push_str("invalid\n");
        return out;
    };
    let nb = g.n_bands();
    writeln!(
        out,
        "bands {nb} latency {} block {}",
        g.latency_samples(),
        g.block_samples()
    )
    .unwrap();
    for b in -1..=nb {
        write!(out, "{:x} ", g.band_frequency(b).to_bits()).unwrap();
    }
    out.push('\n');
    let mut s = vec![0.0f32; len as usize];
    signal(&mut r, &mut s);
    let mut h = FNV;
    let mut frames = 0i64;
    let mut t = 0i64;
    while t < len {
        let n = if r.below(4) == 0 {
            0
        } else {
            1 + i64::from(r.below(9000))
        }
        .min(len - t);
        let ok = g.feed(&s[t as usize..(t + n) as usize]);
        t += n;
        writeln!(out, "feed {n} {} {}", i32::from(ok), i32::from(g.failed())).unwrap();
        drain(&mut g, &mut out, &mut h, &mut frames);
    }
    g.flush();
    drain(&mut g, &mut out, &mut h, &mut frames);
    let late = g.feed(&vec![0.0; 1 + r.below(5) as usize]);
    writeln!(
        out,
        "end {frames} {h:016x} late {} {}",
        i32::from(late),
        i32::from(g.failed())
    )
    .unwrap();
    out
}

fn check(first: u32) {
    crate::test_util::time_limited_to(60, move || {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../gabor-cases/grid.txt");
        let expected = std::fs::read_to_string(path).unwrap();
        let lines: Vec<&str> = expected.lines().collect();
        assert_eq!(lines.len(), 120);
        for c in first..first + 30 {
            let got = case(c);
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
fn randomized_grids_0_to_29_match_c() {
    check(0);
}

#[test]
fn randomized_grids_30_to_59_match_c() {
    check(30);
}

#[test]
fn randomized_grids_60_to_89_match_c() {
    check(60);
}

#[test]
fn randomized_grids_90_to_119_match_c() {
    check(90);
}
