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

//! Combines event points into fingerprints and hashes them
//! (`olaf_fp_extractor.c`).

use alloc::vec::Vec;

use crate::config::Config;
use crate::ep_extractor::EventPoint;

/// Two or three event points. Pairs repeat the second point in the third slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fingerprint {
    pub frequency_bin1: i32,
    pub time_index1: i32,
    pub magnitude1: f32,
    pub frequency_bin2: i32,
    pub time_index2: i32,
    pub magnitude2: f32,
    pub frequency_bin3: i32,
    pub time_index3: i32,
    pub magnitude3: f32,
}

/// `olaf_fp_extractor_print` without its last newline.
impl core::fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        use crate::cfmt::fx;
        writeln!(f, "FP hash: {} ", hash(self))?;
        writeln!(
            f,
            "\tt1: {}, f1: {}, m1: {}",
            self.time_index1,
            self.frequency_bin1,
            fx(self.magnitude1, 3)
        )?;
        writeln!(
            f,
            "\tt2: {}, f2: {}, m2: {}",
            self.time_index2,
            self.frequency_bin2,
            fx(self.magnitude2, 3)
        )?;
        write!(
            f,
            "\tt3: {}, f3: {}, m3: {}",
            self.time_index3,
            self.frequency_bin3,
            fx(self.magnitude3, 3)
        )
    }
}

impl Fingerprint {
    fn from_points(a: &EventPoint, b: &EventPoint, c: &EventPoint) -> Fingerprint {
        Fingerprint {
            frequency_bin1: a.frequency_bin,
            time_index1: a.time_index,
            magnitude1: a.magnitude,
            frequency_bin2: b.frequency_bin,
            time_index2: b.time_index,
            magnitude2: b.magnitude,
            frequency_bin3: c.frequency_bin,
            time_index3: c.time_index,
            magnitude3: c.magnitude,
        }
    }
}

/// Packs three chronological peaks A, B and C into an ordered 34-bit key.
///
/// | Bits  | Value                                  |
/// |-------|----------------------------------------|
/// | 0–5   | (tC - tA) mod 64                       |
/// | 6     | fA > fB                                |
/// | 7     | fB > fC                                |
/// | 8     | fC > fA                                |
/// | 9–10  | same-bin power relation (decay/growth) |
/// | 11    | bit 1 of \|fB - fA\| for fA < 16       |
/// | 12    | (tB - tA) > (tC - tB)                  |
/// | 13    | \|fB - fA\| > \|fC - fB\|              |
/// | 14–21 | fA / 2                                 |
/// | 22–27 | \|fB - fA\| / 4                        |
/// | 28–33 | \|fC - fB\| / 4                        |
///
/// See `olaf_fp_extractor_hash` in `src/olaf_fp_extractor.c` for the rationale.
pub fn hash(f: &Fingerprint) -> u64 {
    let (a, b, c) = (f.frequency_bin1, f.frequency_bin2, f.frequency_bin3);
    let ab = (b - a).abs();
    let bc = (c - b).abs();
    let first = f.time_index2 - f.time_index1;
    let second = f.time_index3 - f.time_index2;

    let mut key = (first.wrapping_add(second) as u64) & 63;
    key |= ((a > b) as u64) << 6;
    key |= ((b > c) as u64) << 7;
    key |= ((c > a) as u64) << 8;
    if second > 0 && a == c {
        if f.magnitude1 > 4.0 * f.magnitude3 {
            key |= 1 << 9;
        } else if f.magnitude3 > 4.0 * f.magnitude1 {
            key |= 2 << 9;
        }
    }
    if second > 0 && a < 16 {
        key |= (((ab >> 1) & 1) as u64) << 11;
    }
    key |= ((first > second) as u64) << 12;
    key |= ((ab > bc) as u64) << 13;
    key |= (((a >> 1) & 255) as u64) << 14;
    key |= (((ab >> 2) & 63) as u64) << 22;
    key |= (((bc >> 2) & 63) as u64) << 28;
    key
}

/// Combines FFT event points into pairs or triplets.
pub struct FpExtractor {
    /// Triplets kept per anchor: two when indexing, four when querying.
    pub triplet_limit: usize,
    /// Fingerprints of the last combination pass.
    pub fingerprints: Vec<Fingerprint>,
    /// Fingerprints extracted so far.
    pub total_fp_extracted: usize,
    /// Capacity hits during combination.
    pub overflows: usize,
    /// Print the first capacity warning. The C stand-alone extractor
    /// (`olaf_fp_extractor_new`) starts with it on; the feature stream off.
    pub warn: bool,
    /// Print each pass, as the stand-alone C extractor does with
    /// `config->verbose`. Off in the feature stream.
    pub verbose: bool,
    eps_per_fp: i32,
    min_time: i32,
    max_time: i32,
    min_freq: i32,
    max_freq: i32,
    max_fingerprints: usize,
    max_usages: i32,
    max_event_points: usize,
}

/// Whether C's `qsort` is Zig's libc one: the C browser module is built
/// with zig for `wasm32-wasi`. Elsewhere the reference is glibc.
const ZIG_LIBC: bool = cfg!(target_arch = "wasm32");

/// Drops event points that can no longer be used, leaving the rest in the
/// order C leaves them where `qsort` is not glibc's (`olaf_fp_extractor.c`,
/// the `!__GLIBC__` branch): all `slots` slots, the dropped ones marked
/// inactive, sorted by time with Zig's unstable sort, inactive ones last.
fn compact_zig(points: &mut Vec<EventPoint>, slots: usize, keep: impl Fn(&EventPoint) -> bool) {
    let inactive = EventPoint {
        frequency_bin: 0,
        time_index: 0,
        magnitude: 0.0,
        usages: -1,
    };
    let mut retained = 0;
    for p in points.iter_mut() {
        if keep(p) {
            retained += 1;
        } else {
            *p = inactive;
        }
    }
    points.resize(slots.max(points.len()), inactive);
    // olaf_ep_compare_event_points(a, b) < 0
    crate::zig_sort::sort(points, |a, b| {
        if a.usages < 0 || b.usages < 0 {
            // (a inactive) - (b inactive) < 0: only a active, b inactive.
            a.usages >= 0
        } else {
            a.time_index < b.time_index
        }
    });
    points.truncate(retained);
}

impl FpExtractor {
    /// An extractor that keeps `triplet_limit` triplets per anchor. Warnings
    /// are off, as in the streaming feature pipeline.
    pub fn new(c: &Config, triplet_limit: usize) -> FpExtractor {
        FpExtractor {
            triplet_limit,
            fingerprints: Vec::with_capacity(c.max_fingerprints),
            total_fp_extracted: 0,
            overflows: 0,
            warn: false,
            verbose: false,
            eps_per_fp: c.number_of_eps_per_fp,
            min_time: c.min_time_distance,
            max_time: c.max_time_distance,
            min_freq: c.min_freq_distance,
            max_freq: c.max_freq_distance,
            max_fingerprints: c.max_fingerprints,
            max_usages: c.max_event_point_usages,
            max_event_points: usize::try_from(c.max_event_points).unwrap_or(0),
        }
    }

    fn warn_overflow(&mut self, slot: usize) {
        if self.overflows != 0 && self.warn {
            crate::ceprintln!(
                "Warning: Fingerprint maximum index {slot} reached, fingerprints are ignored."
            );
            self.warn = false;
        }
    }

    fn extract_triplets(&mut self, events: &[EventPoint], frame: i32) {
        let n = events.len();
        for i in 0..n {
            let a = &events[i];
            if a.time_index > frame - self.max_time {
                break;
            }
            let start = self.fingerprints.len();
            for j in i + 1..n {
                let b = &events[j];
                let dt = b.time_index - a.time_index;
                if dt > self.max_time {
                    break;
                }
                let df = (b.frequency_bin - a.frequency_bin).abs();
                if dt < self.min_time || df < self.min_freq || df > self.max_freq {
                    continue;
                }
                for d in &events[j + 1..n] {
                    let dt2 = d.time_index - b.time_index;
                    if dt2 > self.max_time {
                        break;
                    }
                    let df2 = (d.frequency_bin - b.frequency_bin).abs();
                    if dt2 < self.min_time || df2 < self.min_freq || df2 > self.max_freq {
                        continue;
                    }
                    let mut slot = self.fingerprints.len();
                    let fp = Fingerprint::from_points(a, b, d);
                    if slot - start < self.triplet_limit && slot < self.max_fingerprints {
                        self.fingerprints.push(fp);
                        continue;
                    }
                    if slot - start < self.triplet_limit {
                        self.overflows += 1;
                    }
                    self.warn_overflow(slot);
                    if slot == start {
                        return;
                    }
                    let mut weakest = start;
                    let mut low = f32::INFINITY;
                    for (k, f) in self.fingerprints[start..slot].iter().enumerate() {
                        let score = f.magnitude2 * f.magnitude3;
                        if score < low {
                            weakest = start + k;
                            low = score;
                        }
                    }
                    if b.magnitude * d.magnitude <= low {
                        continue;
                    }
                    slot = weakest;
                    self.fingerprints[slot] = fp;
                }
            }
            if self.verbose {
                for f in &self.fingerprints[start..] {
                    crate::ceprintln!("{f}");
                }
            }
        }
    }

    fn extract_pairs(&mut self, events: &mut [EventPoint], frame: i32) {
        let n = events.len();
        for i in 0..n {
            let (t1, f1, u1) = (
                events[i].time_index,
                events[i].frequency_bin,
                events[i].usages,
            );
            if f1 == 0 && t1 == 0 {
                break;
            }
            if u1 > self.max_usages {
                break;
            }
            if t1 > frame - self.max_time {
                break;
            }
            for j in i + 1..n {
                let (t2, f2, u2) = (
                    events[j].time_index,
                    events[j].frequency_bin,
                    events[j].usages,
                );
                let f_diff = (f1 - f2).abs();
                let t_diff = t2 - t1;
                if u2 > self.max_usages {
                    break;
                }
                if t_diff > self.max_time {
                    break;
                }
                if t_diff >= self.min_time
                    && t_diff <= self.max_time
                    && f_diff >= self.min_freq
                    && f_diff <= self.max_freq
                {
                    if self.fingerprints.len() == self.max_fingerprints {
                        self.overflows += 1;
                        if self.warn {
                            crate::ceprintln!("Warning: Fingerprint maximum index {} reached, fingerprints are ignored, consider increasing config->maxFingerprints if you see this often. ", self.fingerprints.len());
                            self.warn = false;
                        }
                    } else {
                        let (a, b) = (events[i], events[j]);
                        let fp = Fingerprint::from_points(&a, &b, &b);
                        self.fingerprints.push(fp);
                        events[i].usages += 1;
                        events[j].usages += 1;
                        if self.verbose {
                            crate::ceprintln!("{fp}");
                        }
                    }
                }
            }
        }
    }

    /// Appends the fingerprints of the pending event points at hop `frame` to
    /// [`Self::fingerprints`], then drops points that can no longer be used.
    /// Like C, it appends: callers clear the batch once they have used it.
    pub fn extract(&mut self, points: &mut Vec<EventPoint>, frame: i32) {
        if self.verbose {
            crate::ceprintln!("Combining event points into fingerprints: ");
            for (i, p) in points.iter().enumerate() {
                crate::ceprintln!("\t idx: {i}, {p}");
            }
        }
        if self.eps_per_fp == 2 {
            self.extract_pairs(points, frame);
        } else {
            self.extract_triplets(points, frame);
        }
        let Some(last) = points.last() else {
            return;
        };
        let cutoff = last.time_index - self.max_time;
        let max_usages = self.max_usages;
        let keep = |p: &EventPoint| p.time_index > cutoff && p.usages != max_usages;
        if ZIG_LIBC {
            compact_zig(points, self.max_event_points, keep);
        } else {
            // glibc order: compact survivors in their original, chronological order.
            points.retain(keep);
        }
        self.total_fp_extracted += self.fingerprints.len();
        if self.verbose {
            crate::ceprintln!("New EP index {}, cutoffTime {cutoff} ", points.len());
            for (i, p) in points.iter().enumerate() {
                crate::ceprintln!("idx:{i}, {p}");
            }
        }
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    /// The event points of `rust/bench/record_fp_verbose.py`.
    fn points() -> Vec<EventPoint> {
        [
            (100, 10, 1.5),
            (140, 12, 2.25),
            (90, 14, 0.75),
            (120, 15, 3.0),
            (200, 20, 1.0),
            (160, 22, 0.5),
            (110, 30, 2.0),
            (150, 31, 1.25),
        ]
        .iter()
        .map(|&(frequency_bin, time_index, magnitude)| EventPoint {
            frequency_bin,
            time_index,
            magnitude,
            usages: 0,
        })
        .collect()
    }

    /// Two passes of a verbose stand-alone extractor with a small buffer, the
    /// second appending to the first's batch, as the C extractor does.
    fn passes(config: &Config, max_fingerprints: usize) -> (FpExtractor, Vec<EventPoint>, String) {
        let mut c = config.clone();
        c.verbose = true;
        c.max_fingerprints = max_fingerprints;
        let mut fp = FpExtractor::new(&c, 2);
        fp.warn = true;
        fp.verbose = true;
        let mut points = points();
        let ((), captured) = crate::out::capture(|| {
            fp.extract(&mut points, 60);
            fp.extract(&mut points, 80);
        });
        (fp, points, captured.stderr)
    }

    /// The part of the C recording for one case.
    fn recorded(label: &str) -> &'static str {
        let all = include_str!("../../fixtures/fp-extractor-verbose.txt");
        let start = all.find(&format!("=== {label}\n")).unwrap() + label.len() + 5;
        let end = all[start..].find("=== ").map_or(all.len(), |n| start + n);
        &all[start..end]
    }

    #[test]
    fn verbose_pairs_print_like_c() {
        crate::test_util::time_limited(|| {
            let (fp, points, stderr) = passes(&Config::esp_32(), 3);
            assert_eq!(stderr, recorded("pairs"));
            // C: 3 then still 3 (the batch is full), 6 counted, 5 points left.
            assert_eq!(fp.fingerprints.len(), 3);
            assert_eq!(fp.total_fp_extracted, 6);
            let left: Vec<_> = points
                .iter()
                .map(|p| (p.frequency_bin, p.time_index, p.usages))
                .collect();
            assert_eq!(
                left,
                [
                    (120, 15, 1),
                    (200, 20, 0),
                    (160, 22, 0),
                    (110, 30, 0),
                    (150, 31, 0)
                ]
            );
            let hashes: Vec<_> = fp.fingerprints.iter().map(hash).collect();
            assert_eq!(hashes, [42_774_786, 9_220_164, 21_803_269]);
        });
    }

    #[test]
    fn verbose_triplets_print_like_c() {
        crate::test_util::time_limited(|| {
            let (fp, points, stderr) = passes(&Config::default_desktop(), 2);
            assert_eq!(stderr, recorded("triplets"));
            assert_eq!(fp.fingerprints.len(), 2);
            assert_eq!(fp.total_fp_extracted, 4);
            assert_eq!(points.len(), 8);
            let hashes: Vec<_> = fp.fingerprints.iter().map(hash).collect();
            assert_eq!(hashes, [558_670_228, 1_384_948_101]);
        });
    }

    #[test]
    fn quiet_by_default() {
        crate::test_util::time_limited(|| {
            // The feature stream's extractor: no pass log and no capacity
            // warning, though this pass overflows.
            let mut c = Config::esp_32();
            c.max_fingerprints = 3;
            let mut fp = FpExtractor::new(&c, 2);
            let mut points = points();
            let ((), captured) = crate::out::capture(|| fp.extract(&mut points, 60));
            assert_eq!(captured.stderr, "");
            assert_eq!(fp.fingerprints.len(), 3);
            assert_eq!(fp.overflows, 21);
        });
    }
}

#[cfg(test)]
mod zig_order_tests {
    use super::*;

    #[test]
    #[allow(clippy::float_cmp, reason = "an exact copy")]
    fn zig_compaction_keeps_the_usable_points_in_zigs_order() {
        // Three points per hop; the time ties are what Zig's unstable sort
        // reorders. Expected order recorded from Zig 0.17.1's qsort.
        let mut points: Vec<EventPoint> = (0..30)
            .map(|i| EventPoint {
                frequency_bin: i,
                time_index: i / 3 + 10,
                magnitude: 1.0,
                usages: i % 4,
            })
            .collect();
        compact_zig(&mut points, 50, |p| p.time_index > 11 && p.usages != 3);
        let bins: Vec<i32> = points.iter().map(|p| p.frequency_bin).collect();
        assert_eq!(
            bins,
            [6, 8, 9, 10, 14, 12, 13, 17, 16, 20, 18, 22, 21, 25, 24, 26, 29, 28]
        );
        assert!(points.iter().all(|p| p.usages >= 0 && p.magnitude == 1.0));
    }
}
