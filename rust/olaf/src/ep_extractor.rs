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

//! Spectral peak detection on the linear FFT grid (`olaf_ep_extractor.c`).

use alloc::{vec, vec::Vec};

use crate::config::Config;
use crate::max_filter::MaxFilter;

/// Number of FFT magnitude bins.
pub const BINS: usize = 512;
const MASK_BYTES: usize = BINS / 8;

/// One spectral peak and its fingerprint reuse count.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EventPoint {
    pub frequency_bin: i32,
    pub time_index: i32,
    pub magnitude: f32,
    pub usages: i32,
}

/// `olaf_ep_extractor_print_ep` without its newline.
impl core::fmt::Display for EventPoint {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "t:{}, f:{}, u:{}, mag:{}",
            self.time_index,
            self.frequency_bin,
            self.usages,
            crate::cfmt::fx(self.magnitude, 4)
        )
    }
}

/// Per-stream peak detector with a rolling history of filtered spectra.
pub struct EpExtractor {
    rows: usize,
    maxes: Vec<f32>,
    masks: Vec<u8>,
    time_slice: Vec<f32>,
    latest: [f32; BINS],
    filter: MaxFilter,
    /// Active peaks, oldest first. Shared with the fingerprint extractor.
    pub event_points: Vec<EventPoint>,
    head: usize,
    filled: usize,
    /// Peaks dropped because `event_points` was full.
    pub overflows: usize,
    first: usize,
    max_bin: usize,
    half_time: i32,
    min_magnitude: f32,
    max_event_points: usize,
}

impl EpExtractor {
    /// A detector for these settings.
    pub fn new(c: &Config) -> EpExtractor {
        let rows = c.filter_size_time as usize;
        EpExtractor {
            rows,
            maxes: vec![0.0; rows * BINS],
            masks: vec![0; rows * MASK_BYTES],
            time_slice: vec![0.0; rows],
            latest: [0.0; BINS],
            filter: MaxFilter::new(),
            event_points: Vec::with_capacity(c.max_event_points as usize),
            head: 0,
            filled: 0,
            overflows: 0,
            first: c.min_frequency_bin.max(9) as usize,
            max_bin: c.max_frequency_bin as usize,
            half_time: c.half_filter_size_time,
            min_magnitude: c.min_event_point_magnitude,
            max_event_points: c.max_event_points as usize,
        }
    }

    /// The most recent spectrum.
    pub fn magnitudes(&self) -> &[f32; BINS] {
        &self.latest
    }

    /// Loads the next power (or amplitude) spectrum for [`Self::extract`].
    pub fn set_input(&mut self, power: &[f32; BINS]) {
        self.latest = *power;
    }

    /// Processes the spectrum loaded with [`Self::set_input`] at hop `frame`.
    pub fn extract(&mut self, frame: i32) {
        let rows = self.rows;
        let max_bin = self.max_bin;
        {
            let row = &mut self.maxes[self.head * BINS..(self.head + 1) * BINS];
            let mask = &mut self.masks[self.head * MASK_BYTES..(self.head + 1) * MASK_BYTES];
            mask.fill(0);
            row[..9].fill(0.0);
            row[max_bin + 1..].fill(0.0);
            self.filter.apply(&self.latest, max_bin + 1, row);
            // A bin is a peak when it is loud enough and equals its
            // neighbourhood maximum. Built 8 bins at a time without branches.
            let (first, min) = (self.first, self.min_magnitude);
            #[expect(
                clippy::needless_range_loop,
                reason = "byte indexes mask, latest and row together"
            )]
            for byte in first / 8..=max_bin / 8 {
                let base = byte * 8;
                let values: &[f32; 8] = self.latest[base..base + 8].try_into().expect("8 bins"); // INFALLIBLE: max_bin < BINS
                let maxes: &mut [f32; 8] = (&mut row[base..base + 8]).try_into().expect("8 bins"); // INFALLIBLE: max_bin < BINS
                let mut bits = 0u32;
                for k in 0..8 {
                    bits |= (((values[k] >= min) & (values[k] == maxes[k])) as u32) << k;
                }
                // Only bins first..=max_bin take part.
                if base < first {
                    bits &= !0u32 << (first - base);
                }
                if base + 7 > max_bin {
                    bits &= (1u32 << (max_bin + 1 - base)) - 1;
                }
                mask[byte] = bits as u8;
                for k in 0..8 {
                    // Preserve the input sign for tied zeros.
                    if bits >> k & 1 != 0 {
                        maxes[k] = values[k];
                    }
                }
            }
        }

        self.head += 1;
        if self.head == rows {
            self.head = 0;
        }
        if self.filled < rows {
            self.filled += 1;
        }
        if self.filled < rows {
            return;
        }

        // head now points to the oldest row. With an even window the legacy
        // timestamp precedes the physical centre by one hop.
        let center = (self.head + self.half_time as usize) % rows;
        let mask_at = center * MASK_BYTES;
        let row_at = center * BINS;
        for byte in self.first / 8..=max_bin / 8 {
            let mut bits = self.masks[mask_at + byte] as u32;
            let mut j = byte * 8;
            while bits != 0 {
                if bits & 1 != 0 {
                    let mut slot = self.head;
                    for t in 0..rows {
                        self.time_slice[t] = self.maxes[slot * BINS + j];
                        slot += 1;
                        if slot == rows {
                            slot = 0;
                        }
                    }
                    let mut max = -10000000.0f32;
                    for &v in &self.time_slice {
                        if v > max {
                            max = v;
                        }
                    }
                    let value = self.maxes[row_at + j];
                    if value == max {
                        if self.event_points.len() == self.max_event_points {
                            self.overflows += 1;
                        } else {
                            self.event_points.push(EventPoint {
                                frequency_bin: j as i32,
                                time_index: frame - self.half_time,
                                magnitude: value,
                                usages: 0,
                            });
                        }
                    }
                }
                j += 1;
                bits >>= 1;
            }
        }
    }
}
