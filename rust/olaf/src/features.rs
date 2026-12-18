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

//! Pull-based streaming feature extraction (`olaf_features.c`): spectra in,
//! fingerprint batches out.

use crate::config::Config;
use crate::ep_extractor::{EpExtractor, EventPoint, BINS};
use crate::fp_extractor::{Fingerprint, FpExtractor};
use alloc::vec::Vec;

/// Result of one pull.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// A batch is ready (it may hold no fingerprints).
    Ready,
    /// Supply the next frame, or close the input.
    NeedInput,
    /// All input was consumed.
    Eof,
    /// The input failed.
    Error,
}

/// Per-recording totals.
#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub frames: usize,
    pub peaks: usize,
    pub fingerprints: usize,
    pub peak_overflows: usize,
    pub fingerprint_overflows: usize,
}

/// Feature stream for one recording.
pub struct Features {
    ep: EpExtractor,
    fp: FpExtractor,
    threshold: usize,
    totals: Totals,
    status: Status,
    /// A spectrum is waiting in the peak extractor's input buffer.
    pending: bool,
    closed: bool,
    failed: bool,
    /// The new peaks of the last `Ready` batch, when kept (see
    /// [`Self::keep_peaks`]).
    peaks: Option<Vec<EventPoint>>,
}

impl Features {
    /// A stream for these settings. Queries keep four triplets per anchor.
    #[must_use]
    pub fn new(c: &Config, query: bool) -> Features {
        Features {
            ep: EpExtractor::new(c),
            fp: FpExtractor::new(c, if query { 4 } else { 2 }),
            threshold: c.event_point_threshold as usize,
            totals: Totals::default(),
            status: Status::NeedInput,
            pending: false,
            closed: false,
            failed: false,
            peaks: None,
        }
    }

    /// Supplies the next power spectrum.
    pub fn push(&mut self, power: &[f32; BINS]) {
        self.ep.set_input(power);
        self.pending = true;
    }

    /// Marks the end of the input.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// Reports an input error.
    pub fn fail(&mut self) {
        self.failed = true;
    }

    /// Jumps the frame counter, for tests of very long streams.
    #[cfg(test)]
    pub(crate) fn skip_to_frame(&mut self, frame: usize) {
        self.totals.frames = frame;
    }

    /// Keeps the new peaks of every `Ready` batch for [`Self::peaks`]
    /// (`Olaf_Feature_Batch.peaks`), as the browser module shows them.
    pub fn keep_peaks(&mut self) {
        self.peaks.get_or_insert_with(Vec::new);
    }

    /// The peaks found in the frame of the last `Ready` batch, as they were
    /// before fingerprints were combined. Empty unless [`Self::keep_peaks`]
    /// was called.
    #[must_use]
    pub fn peaks(&self) -> &[EventPoint] {
        self.peaks.as_deref().unwrap_or(&[])
    }

    /// The most recent spectrum (`olaf_features_magnitudes`).
    #[must_use]
    pub fn magnitudes(&self) -> &[f32; BINS] {
        self.ep.magnitudes()
    }

    /// Current totals.
    #[must_use]
    pub fn totals(&self) -> &Totals {
        &self.totals
    }

    fn combine(&mut self, frame: i32) {
        self.fp.extract(&mut self.ep.event_points, frame);
        self.totals.fingerprints = self.fp.total_fp_extracted;
        self.totals.fingerprint_overflows = self.fp.overflows;
    }

    /// Pulls until fingerprints, new peaks or a reader status are available.
    /// The fingerprints of a `Ready` batch are in [`Self::fingerprints`].
    #[expect(
        clippy::should_implement_trait,
        reason = "returns a status every call, not an Option"
    )]
    pub fn next(&mut self) -> Status {
        self.fp.fingerprints.clear();
        if let Some(peaks) = &mut self.peaks {
            peaks.clear();
        }
        if self.status == Status::Eof || self.status == Status::Error {
            return self.status;
        }
        if self.failed {
            self.status = Status::Error;
            return self.status;
        }
        while core::mem::take(&mut self.pending) {
            if self.totals.frames == i32::MAX as usize {
                self.status = Status::Error;
                return self.status;
            }
            let frame = self.totals.frames as i32;
            self.totals.frames += 1;
            let previous = self.ep.event_points.len();
            self.ep.extract(frame);
            let count = self.ep.event_points.len();
            let peaks = count - previous;
            if let Some(kept) = &mut self.peaks {
                kept.extend_from_slice(&self.ep.event_points[previous..count]);
            }
            self.totals.peaks += peaks;
            self.totals.peak_overflows = self.ep.overflows;
            if count > self.threshold {
                self.combine(frame);
                return Status::Ready;
            }
            if peaks != 0 {
                return Status::Ready;
            }
        }
        if !self.closed {
            return Status::NeedInput;
        }
        self.status = Status::Eof;
        if self.ep.event_points.is_empty() {
            return Status::Eof;
        }
        // One last combination at the next input tick.
        self.combine(self.totals.frames as i32);
        if self.fp.fingerprints.is_empty() {
            Status::Eof
        } else {
            Status::Ready
        }
    }

    /// Fingerprints of the last `Ready` batch.
    #[must_use]
    pub fn fingerprints(&self) -> &[Fingerprint] {
        &self.fp.fingerprints
    }
}
