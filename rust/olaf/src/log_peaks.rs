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

//! Local power maxima on a logarithmic frequency axis (`olaf_log_peaks.c`).

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    reason = "conversions and exact comparisons follow the C code"
)]

use alloc::{vec, vec::Vec};

/// Windows up to this radius use direct passes, wider ones a monotone queue.
const DIRECT_RADIUS: usize = 16;

/// Per-stream peak detector (`Olaf_Log_Peaks`): a ring of the last `time`
/// frames and their frequency maxima.
pub struct LogPeaks {
    bins: usize,
    radius: usize,
    length: usize,
    before: usize,
    after: usize,
    indices: Vec<i64>,
    deque: Vec<usize>,
    power: Vec<f32>,
    maxima: Vec<f32>,
    threshold: f32,
    first: usize,
    pending: usize,
    past: usize,
    closed: bool,
}

impl LogPeaks {
    /// `olaf_log_peaks_new`: `width` is a positive odd neighbourhood width
    /// of at most `bins`, `time` at least two frames, and peaks must be
    /// strictly above the nonnegative `threshold`.
    #[must_use]
    pub fn new(bins: usize, width: i32, time: i32, threshold: f32) -> Option<LogPeaks> {
        if bins == 0
            || bins > i32::MAX as usize
            || width <= 0
            || width & 1 == 0
            || width as usize > bins
            || time < 2
            || !threshold.is_finite()
            || threshold < 0.0
        {
            return None;
        }
        let length = time as usize;
        let size = length.checked_mul(bins)?;
        let radius = width as usize / 2;
        let before = length / 2;
        Some(LogPeaks {
            bins,
            radius,
            length,
            before,
            after: length - 1 - before,
            indices: vec![0; length],
            deque: if radius > DIRECT_RADIUS {
                vec![0; bins]
            } else {
                Vec::new()
            },
            power: vec![0.0; size],
            maxima: vec![0.0; size],
            threshold,
            first: 0,
            pending: 0,
            past: 0,
            closed: false,
        })
    }

    /// Frequency maxima of `power` into ring row `row`. `false` for a
    /// negative or non-finite value.
    fn filter(&mut self, row: usize, power: &[f32]) -> bool {
        let n = self.bins;
        if self.radius <= DIRECT_RADIUS {
            if power.iter().any(|p| !p.is_finite() || *p < 0.0) {
                return false;
            }
            let out = &mut self.maxima[row * n..(row + 1) * n];
            out.copy_from_slice(power);
            // Maxima are only compared, so which zero `max` keeps of 0 and
            // -0 doesn't matter.
            for k in 1..=self.radius {
                for i in k..n {
                    out[i] = out[i].max(power[i - k]);
                }
                for i in 0..n - k {
                    out[i] = out[i].max(power[i + k]);
                }
            }
            return true;
        }
        let (mut head, mut tail, mut right) = (0, 0, 0);
        for i in 0..n {
            while head < tail && self.deque[head] + self.radius < i {
                head += 1;
            }
            while right < n && right <= i + self.radius {
                if !power[right].is_finite() || power[right] < 0.0 {
                    return false;
                }
                while head < tail && power[self.deque[tail - 1]] < power[right] {
                    tail -= 1;
                }
                self.deque[tail] = right;
                tail += 1;
                right += 1;
            }
            self.maxima[row * n + i] = power[self.deque[head]];
        }
        true
    }

    /// Ties go to the earliest frame, then the lowest bin, and a peak needs
    /// contrast even at truncated edges.
    fn is_peak(&self, bin: usize, value: f32) -> bool {
        let lo = bin.saturating_sub(self.radius);
        let hi = (bin + self.radius).min(self.bins - 1);
        let mut contrast = false;
        for k in 0..self.past + self.pending {
            let offset = ((self.first + k) % self.length) * self.bins;
            let max = self.maxima[offset + bin];
            if max > value || (max == value && k < self.past) {
                return false;
            }
            // C also sets contrast when max < value. The maxima cover the
            // same window, so the scan below finds that contrast anyway.
            if k == self.past || !contrast {
                for i in lo..=hi {
                    let x = self.power[offset + i];
                    if k == self.past && i < bin && x == value {
                        return false;
                    }
                    if x < value {
                        contrast = true;
                    }
                }
            }
        }
        contrast
    }

    fn emit(&mut self, cb: &mut dyn FnMut(i64, i32, f32) -> bool) -> bool {
        let center = (self.first + self.past) % self.length;
        for i in 0..self.bins {
            let pos = center * self.bins + i;
            let value = self.power[pos];
            if value > self.threshold
                && self.maxima[pos] == value
                && self.is_peak(i, value)
                && !cb(self.indices[center], i as i32, value)
            {
                self.closed = true;
                return false;
            }
        }
        self.pending -= 1;
        if self.past < self.before {
            self.past += 1;
        } else {
            self.first = (self.first + 1) % self.length;
        }
        true
    }

    /// `olaf_log_peaks_feed`: add one frame (`power`, `bins` values, at hop
    /// `frame`) and report ready peaks as `(frame, bin, power)`. `false` for
    /// invalid input, a closed detector or a callback that stops.
    pub fn feed(
        &mut self,
        power: &[f32],
        frame: i64,
        cb: &mut dyn FnMut(i64, i32, f32) -> bool,
    ) -> bool {
        if self.closed || power.len() != self.bins {
            return false;
        }
        let row = (self.first + self.past + self.pending) % self.length;
        if !self.filter(row, power) {
            return false;
        }
        self.power[row * self.bins..(row + 1) * self.bins].copy_from_slice(power);
        self.indices[row] = frame;
        self.pending += 1;
        self.pending <= self.after || self.emit(cb)
    }

    /// `olaf_log_peaks_flush`: report the remaining peaks at the end.
    pub fn flush(&mut self, cb: &mut dyn FnMut(i64, i32, f32) -> bool) -> bool {
        if self.closed {
            return self.pending == 0;
        }
        self.closed = true;
        while self.pending != 0 {
            if !self.emit(cb) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
#[allow(clippy::cast_precision_loss, reason = "small test values")]
mod tests {
    use super::*;

    fn run(width: i32, time: i32, frames: &[Vec<f32>]) -> Vec<(i64, i32, f32)> {
        let mut p = LogPeaks::new(frames[0].len(), width, time, 0.5).unwrap();
        let mut out = Vec::new();
        for (t, f) in frames.iter().enumerate() {
            assert!(p.feed(f, t as i64, &mut |t, b, v| {
                out.push((t, b, v));
                true
            }));
        }
        assert!(p.flush(&mut |t, b, v| {
            out.push((t, b, v));
            true
        }));
        assert!(p.flush(&mut |_, _, _| true));
        assert!(!p.feed(&frames[0], 99, &mut |_, _, _| true));
        out
    }

    fn frames(n: usize, bins: usize, peaks: &[(usize, usize, f32)]) -> Vec<Vec<f32>> {
        let mut f = vec![vec![0.1; bins]; n];
        for &(t, b, v) in peaks {
            f[t][b] = v;
        }
        f
    }

    #[test]
    fn finds_isolated_peaks_with_either_filter() {
        crate::test_util::time_limited(|| {
            let f = frames(
                12,
                60,
                &[(2, 5, 3.0), (6, 40, 2.0), (6, 42, 1.5), (10, 59, 4.0)],
            );
            for width in [3, 5, 35, 41] {
                let got = run(width, 4, &f);
                assert!(got.contains(&(2, 5, 3.0)), "{width}: {got:?}");
                assert!(got.contains(&(6, 40, 2.0)), "{width}");
                assert!(got.contains(&(10, 59, 4.0)), "{width}");
                assert_eq!(got.contains(&(6, 42, 1.5)), width < 5, "{width}");
            }
        });
    }

    #[test]
    fn ties_go_to_the_earliest_frame_and_lowest_bin() {
        crate::test_util::time_limited(|| {
            let f = frames(8, 20, &[(3, 7, 2.0), (3, 9, 2.0), (4, 7, 2.0)]);
            assert_eq!(run(5, 4, &f), vec![(3, 7, 2.0)]);
            let flat = vec![vec![1.0; 20]; 6];
            assert!(run(3, 3, &flat).is_empty(), "a plateau has no contrast");
        });
    }

    #[test]
    fn validates_input() {
        crate::test_util::time_limited(|| {
            assert!(LogPeaks::new(0, 3, 4, 0.0).is_none());
            assert!(LogPeaks::new(10, 4, 4, 0.0).is_none());
            assert!(LogPeaks::new(10, 11, 4, 0.0).is_none());
            assert!(LogPeaks::new(10, 3, 1, 0.0).is_none());
            assert!(LogPeaks::new(10, 3, 4, -1.0).is_none());
            assert!(LogPeaks::new(10, 3, 4, f32::NAN).is_none());
            assert!(LogPeaks::new(10, -1, 4, 0.0).is_none());
            let mut p = LogPeaks::new(4, 3, 2, 0.0).unwrap();
            assert!(!p.feed(&[1.0, 2.0], 0, &mut |_, _, _| true));
            assert!(!p.feed(&[1.0, -2.0, 0.0, 0.0], 0, &mut |_, _, _| true));
            let mut wide = LogPeaks::new(40, 39, 2, 0.0).unwrap();
            let mut bad = vec![0.0; 40];
            bad[30] = f32::INFINITY;
            assert!(!wide.feed(&bad, 0, &mut |_, _, _| true));
        });
    }

    #[test]
    fn a_stopping_callback_closes_the_detector() {
        crate::test_util::time_limited(|| {
            let f = frames(6, 10, &[(1, 3, 2.0), (2, 8, 2.0)]);
            let mut p = LogPeaks::new(10, 3, 2, 0.5).unwrap();
            let mut stopped = false;
            for (t, x) in f.iter().enumerate() {
                if !p.feed(x, t as i64, &mut |_, _, _| false) {
                    stopped = true;
                    break;
                }
            }
            assert!(stopped);
            assert!(!p.flush(&mut |_, _, _| true));
        });
    }
}
