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

//! `olaf_ep_extractor.h` and `olaf_fp_extractor.h`: the stand-alone peak
//! detector and fingerprint extractor, with their C buffers.
//!
//! In C the two share one event point buffer: the peak detector appends to
//! it, the fingerprint extractor counts usages in it and compacts it, and a
//! caller may read or edit it in between. Here each call copies the C buffer
//! into the Rust extractor, runs it and copies the result back.

use std::ffi::c_int;
use std::ptr;

use olaf_core::ep_extractor::{EpExtractor, EventPoint, BINS};
use olaf_core::fp_extractor::{hash, Fingerprint, FpExtractor};

use crate::config::{self, OlafConfig};

/// `Olaf_Event_Point`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OlafEventPoint {
    pub frequency_bin: c_int,
    pub time_index: c_int,
    pub magnitude: f32,
    pub usages: c_int,
}

impl From<OlafEventPoint> for EventPoint {
    fn from(p: OlafEventPoint) -> EventPoint {
        EventPoint {
            frequency_bin: p.frequency_bin,
            time_index: p.time_index,
            magnitude: p.magnitude,
            usages: p.usages,
        }
    }
}

impl From<&EventPoint> for OlafEventPoint {
    fn from(p: &EventPoint) -> OlafEventPoint {
        OlafEventPoint {
            frequency_bin: p.frequency_bin,
            time_index: p.time_index,
            magnitude: p.magnitude,
            usages: p.usages,
        }
    }
}

/// `Olaf_Event_Points`.
#[repr(C)]
pub struct OlafEventPoints {
    pub event_points: *mut OlafEventPoint,
    pub event_point_index: c_int,
}

/// `Olaf_Fingerprint`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OlafFingerprint {
    pub frequency_bin1: c_int,
    pub time_index1: c_int,
    pub magnitude1: f32,
    pub frequency_bin2: c_int,
    pub time_index2: c_int,
    pub magnitude2: f32,
    pub frequency_bin3: c_int,
    pub time_index3: c_int,
    pub magnitude3: f32,
}

impl From<OlafFingerprint> for Fingerprint {
    fn from(f: OlafFingerprint) -> Fingerprint {
        Fingerprint {
            frequency_bin1: f.frequency_bin1,
            time_index1: f.time_index1,
            magnitude1: f.magnitude1,
            frequency_bin2: f.frequency_bin2,
            time_index2: f.time_index2,
            magnitude2: f.magnitude2,
            frequency_bin3: f.frequency_bin3,
            time_index3: f.time_index3,
            magnitude3: f.magnitude3,
        }
    }
}

impl From<&Fingerprint> for OlafFingerprint {
    fn from(f: &Fingerprint) -> OlafFingerprint {
        OlafFingerprint {
            frequency_bin1: f.frequency_bin1,
            time_index1: f.time_index1,
            magnitude1: f.magnitude1,
            frequency_bin2: f.frequency_bin2,
            time_index2: f.time_index2,
            magnitude2: f.magnitude2,
            frequency_bin3: f.frequency_bin3,
            time_index3: f.time_index3,
            magnitude3: f.magnitude3,
        }
    }
}

/// `Olaf_Fingerprints`.
#[repr(C)]
pub struct OlafFingerprints {
    pub fingerprints: *mut OlafFingerprint,
    pub fingerprint_index: usize,
}

impl OlafFingerprints {
    /// The fingerprints in use.
    ///
    /// # Safety
    /// `fingerprints` points to at least `fingerprint_index` fingerprints.
    pub unsafe fn to_core(&self) -> Vec<Fingerprint> {
        if self.fingerprint_index == 0 {
            return Vec::new();
        }
        // SAFETY: guaranteed by the caller.
        unsafe { std::slice::from_raw_parts(self.fingerprints, self.fingerprint_index) }
            .iter()
            .map(|&f| f.into())
            .collect()
    }
}

/// The power spectrum of an ordered real FFT, as `olaf_ep_extractor_extract`
/// computes it: `re² + im²` per bin, or its square root.
pub fn power(fft: &[f32], sqrt_magnitude: bool) -> [f32; BINS] {
    let mut out = [0.0f32; BINS];
    for (p, c) in out.iter_mut().zip(fft.chunks_exact(2)) {
        let power = c[0] * c[0] + c[1] * c[1];
        *p = if sqrt_magnitude {
            f64::from(power).sqrt() as f32
        } else {
            power
        };
    }
    out
}

/// `Olaf_EP_Extractor`.
pub struct OlafEpExtractor {
    config: *const OlafConfig,
    ep: EpExtractor,
    buffer: Vec<OlafEventPoint>,
    points: OlafEventPoints,
}

impl OlafEpExtractor {
    /// Runs the detector on the spectrum loaded into it, with the C buffer as
    /// its event point list.
    fn process(&mut self, frame: c_int) -> *mut OlafEventPoints {
        let n = usize::try_from(self.points.event_point_index).unwrap_or(0);
        self.ep.event_points.clear();
        self.ep.event_points.extend(
            self.buffer[..n.min(self.buffer.len())]
                .iter()
                .map(|&p| EventPoint::from(p)),
        );
        self.ep.extract(frame);
        for (slot, p) in self.buffer.iter_mut().zip(&self.ep.event_points) {
            *slot = p.into();
        }
        self.points.event_point_index = self.ep.event_points.len() as c_int;
        &mut self.points
    }
}

/// A peak detector for these settings.
#[no_mangle]
pub unsafe extern "C" fn olaf_ep_extractor_new(config: *mut OlafConfig) -> *mut OlafEpExtractor {
    // SAFETY: the caller passes NULL or a live configuration.
    let c = unsafe { config::get(config) };
    if !config::check(config::ep_error(c)) {
        return ptr::null_mut();
    }
    let Some(c) = c else {
        return ptr::null_mut();
    };
    let mut e = Box::new(OlafEpExtractor {
        config,
        ep: EpExtractor::new(&c.to_core()),
        buffer: vec![OlafEventPoint::default(); c.max_event_points as usize],
        points: OlafEventPoints {
            event_points: ptr::null_mut(),
            event_point_index: 0,
        },
    });
    e.points.event_points = e.buffer.as_mut_ptr();
    Box::into_raw(e)
}

/// Prints one event point to standard error.
#[no_mangle]
pub extern "C" fn olaf_ep_extractor_print_ep(e: OlafEventPoint) {
    crate::eprintf!("{}\n", EventPoint::from(e));
}

/// Processes one ordered real FFT of 1024 floats at hop `audio_block_index`.
#[no_mangle]
pub unsafe extern "C" fn olaf_ep_extractor_extract(
    olaf_ep_extractor: *mut OlafEpExtractor,
    fft_magnitudes: *mut f32,
    audio_block_index: c_int,
) -> *mut OlafEventPoints {
    // SAFETY: the caller passes a live extractor and 1024 floats.
    let (e, fft) = unsafe {
        (
            &mut *olaf_ep_extractor,
            std::slice::from_raw_parts(fft_magnitudes, 2 * BINS),
        )
    };
    // SAFETY: the configuration outlives the extractor.
    let sqrt = unsafe { (*e.config).sqrt_magnitude };
    e.ep.set_input(&power(fft, sqrt));
    e.process(audio_block_index)
}

/// Processes 512 power values (or amplitudes) at hop `audio_block_index`.
#[no_mangle]
pub unsafe extern "C" fn olaf_ep_extractor_extract_power(
    ep_extractor: *mut OlafEpExtractor,
    power: *const f32,
    audio_block_index: c_int,
) -> *mut OlafEventPoints {
    // SAFETY: the caller passes a live extractor and 512 floats.
    let (e, power) = unsafe { (&mut *ep_extractor, &*power.cast::<[f32; BINS]>()) };
    e.ep.set_input(power);
    e.process(audio_block_index)
}

/// The latest spectrum.
#[no_mangle]
pub unsafe extern "C" fn olaf_ep_extractor_mags(
    olaf_ep_extractor: *mut OlafEpExtractor,
) -> *mut f32 {
    // SAFETY: the caller passes a live extractor. C hands out a mutable
    // pointer to the same buffer.
    unsafe { (*olaf_ep_extractor).ep.magnitudes().as_ptr().cast_mut() }
}

/// Frees a peak detector and its event point buffer.
#[no_mangle]
pub unsafe extern "C" fn olaf_ep_extractor_destroy(olaf_ep_extractor: *mut OlafEpExtractor) {
    if !olaf_ep_extractor.is_null() {
        // SAFETY: the pointer came from olaf_ep_extractor_new.
        drop(unsafe { Box::from_raw(olaf_ep_extractor) });
    }
}

/// `Olaf_FP_Extractor`.
pub struct OlafFpExtractor {
    fp: FpExtractor,
    buffer: Vec<OlafFingerprint>,
    fingerprints: OlafFingerprints,
}

fn fp_new(config: *mut OlafConfig, triplet_limit: usize) -> *mut OlafFpExtractor {
    // SAFETY: the caller passes NULL or a live configuration.
    let c = unsafe { config::get(config) };
    if !config::check(config::fp_error(c)) {
        return ptr::null_mut();
    }
    let Some(c) = c else {
        return ptr::null_mut();
    };
    let mut fp = FpExtractor::new(&c.to_core(), triplet_limit);
    fp.warn = true;
    fp.verbose = c.verbose;
    let mut e = Box::new(OlafFpExtractor {
        fp,
        buffer: vec![OlafFingerprint::default(); c.max_fingerprints],
        fingerprints: OlafFingerprints {
            fingerprints: ptr::null_mut(),
            fingerprint_index: 0,
        },
    });
    e.fingerprints.fingerprints = e.buffer.as_mut_ptr();
    Box::into_raw(e)
}

/// An index extractor: up to two FFT triplets per anchor.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_extractor_new(config: *mut OlafConfig) -> *mut OlafFpExtractor {
    fp_new(config, 2)
}

/// A query extractor: up to four FFT triplets per anchor.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_extractor_query_new(
    config: *mut OlafConfig,
) -> *mut OlafFpExtractor {
    fp_new(config, 4)
}

/// Frees an extractor.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_extractor_destroy(olaf_fp_extractor: *mut OlafFpExtractor) {
    if !olaf_fp_extractor.is_null() {
        // SAFETY: the pointer came from olaf_fp_extractor_new.
        drop(unsafe { Box::from_raw(olaf_fp_extractor) });
    }
}

/// Appends the fingerprints of `eps` to the extractor's buffer, counts
/// usages in `eps` and drops the points that can no longer be used.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_extractor_extract(
    olaf_fp_extractor: *mut OlafFpExtractor,
    eps: *mut OlafEventPoints,
    audio_block_index: c_int,
) -> *mut OlafFingerprints {
    // SAFETY: the caller passes a live extractor and event point list.
    let (e, eps) = unsafe { (&mut *olaf_fp_extractor, &mut *eps) };
    let n = usize::try_from(eps.event_point_index).unwrap_or(0);
    let mut points: Vec<EventPoint> = if n == 0 {
        Vec::new()
    } else {
        // SAFETY: the list holds event_point_index points.
        unsafe { std::slice::from_raw_parts(eps.event_points, n) }
            .iter()
            .map(|&p| p.into())
            .collect()
    };
    e.fp.fingerprints.clear();
    let held = e.fingerprints.fingerprint_index.min(e.buffer.len());
    e.fp.fingerprints
        .extend(e.buffer[..held].iter().map(|&f| Fingerprint::from(f)));
    e.fp.extract(&mut points, audio_block_index);
    for (slot, f) in e.buffer.iter_mut().zip(&e.fp.fingerprints) {
        *slot = f.into();
    }
    e.fingerprints.fingerprint_index = e.fp.fingerprints.len();
    if n != 0 {
        // SAFETY: the list has room for the n points it held; fewer remain.
        let out = unsafe { std::slice::from_raw_parts_mut(eps.event_points, n) };
        for (slot, p) in out.iter_mut().zip(&points) {
            *slot = p.into();
        }
        eps.event_point_index = points.len() as c_int;
    }
    &mut e.fingerprints
}

/// Fingerprints extracted so far.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_extractor_total(fp_extractor: *mut OlafFpExtractor) -> usize {
    // SAFETY: the caller passes a live extractor.
    unsafe { (*fp_extractor).fp.total_fp_extracted }
}

/// The 34-bit lookup key of a fingerprint.
#[no_mangle]
pub extern "C" fn olaf_fp_extractor_hash(f: OlafFingerprint) -> u64 {
    hash(&f.into())
}

/// Prints a fingerprint to standard error.
#[no_mangle]
pub extern "C" fn olaf_fp_extractor_print(f: OlafFingerprint) {
    crate::eprintf!("{}\n", Fingerprint::from(f));
}
