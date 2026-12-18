//! Spectral peak detection on the linear FFT grid (`olaf_ep_extractor.c`).

use crate::config::Config;
use crate::max_filter::max_filter;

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

/// Per-stream peak detector with a rolling history of filtered spectra.
pub struct EpExtractor {
    rows: usize,
    maxes: Vec<f32>,
    masks: Vec<u8>,
    time_slice: Vec<f32>,
    latest: [f32; BINS],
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

    /// Processes one power (or amplitude) spectrum at hop `frame`.
    pub fn extract_power(&mut self, power: &[f32; BINS], frame: i32) {
        self.latest = *power;
        let rows = self.rows;
        let max_bin = self.max_bin;
        {
            let row = &mut self.maxes[self.head * BINS..(self.head + 1) * BINS];
            let mask = &mut self.masks[self.head * MASK_BYTES..(self.head + 1) * MASK_BYTES];
            mask.fill(0);
            row[..9].fill(0.0);
            row[max_bin + 1..].fill(0.0);
            max_filter(&self.latest, max_bin + 1, row);
            for j in self.first..=max_bin {
                let value = self.latest[j];
                if value >= self.min_magnitude && value == row[j] {
                    mask[j / 8] |= 1 << (j % 8);
                    row[j] = value; // Preserve the input sign for tied zeros.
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
