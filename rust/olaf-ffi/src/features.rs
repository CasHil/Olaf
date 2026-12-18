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

//! `olaf_features.h`: the pull-based feature stream in caller-owned memory.
//!
//! C keeps the whole stream in the memory the caller binds, and has no
//! destroy function: the caller frees the memory. The Rust peak detector and
//! fingerprint extractor keep their buffers on the heap, so the caller's
//! memory holds a header with C's counters and latest spectrum, the output
//! spans the batches point to, and a pointer to the Rust state. The state is
//! freed as soon as the stream ends (end of input or an error), and when the
//! stream is reset or bound again. Everything a caller may still read after
//! the end (totals, the latest spectrum, the last batch) lives in the
//! caller's memory. Only a stream abandoned mid-way keeps its state, as a C
//! stream abandoned mid-way keeps whatever it pointed to.

use std::collections::BTreeSet;
use std::ffi::{c_int, c_void};
use std::mem::{align_of, size_of};
use std::ptr;
use std::sync::Mutex;

use olaf_core::ep_extractor::{EpExtractor, BINS};
use olaf_core::fp_extractor::FpExtractor;

use crate::config::{self, OlafConfig};
use crate::extractors::{
    power, OlafEventPoint, OlafEventPoints, OlafFingerprint, OlafFingerprints,
};

/// `Olaf_Status`.
pub const OLAF_READY: c_int = 0;
pub const OLAF_NEED_INPUT: c_int = 1;
pub const OLAF_EOF: c_int = 2;
pub const OLAF_ERROR: c_int = 3;

/// `Olaf_Feature_Reader`.
#[repr(C)]
pub struct OlafFeatureReader {
    pub frames: *const f32,
    pub count: usize,
    pub power: bool,
    pub closed: bool,
    pub failed: bool,
    pub query: bool,
}

/// `Olaf_Feature_Batch`.
#[repr(C)]
pub struct OlafFeatureBatch {
    pub peaks: *const OlafEventPoint,
    pub peak_count: usize,
    pub fingerprints: *const OlafFingerprint,
    pub fingerprint_count: usize,
    pub combination: *const OlafEventPoint,
    pub combination_count: usize,
}

/// `Olaf_Feature_Totals`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OlafFeatureTotals {
    pub frames: usize,
    pub peaks: usize,
    pub fingerprints: usize,
    pub peak_overflows: usize,
    pub fingerprint_overflows: usize,
}

/// The layout of C's `struct Olaf_Features` (`olaf_features_storage.h`),
/// only for its size and alignment: `olaf_features_bytes` returns the same
/// number as C, and this crate's header fits in that space.
#[repr(C)]
struct CFeatures {
    ep_config: *const c_void,
    maxes: *mut f32,
    time_slice: *mut f32,
    masks: *mut u8,
    latest: [f32; BINS],
    event_points: OlafEventPoints,
    head: c_int,
    filled: c_int,
    ep_overflows: usize,
    triplet_limit: c_int,
    fingerprints: OlafFingerprints,
    fp_config: *const c_void,
    total_fp_extracted: usize,
    fp_overflows: usize,
    verbose: bool,
    warn: bool,
    reader: *mut c_void,
    snapshot: *mut c_void,
    totals: OlafFeatureTotals,
    status: c_int,
}

/// C's `OLAF_MASK_BYTES` and the fixed capacities of `Olaf_Feature_Stream`
/// on a desktop.
const MASK_BYTES: usize = BINS / 8;
const OLAF_ROWS: c_int = 24;
const OLAF_POINTS: c_int = 50;
const OLAF_PRINTS: usize = 30;

const MAGIC: u64 = 0x6f6c_6166_5f72_7331; // "olaf_rs1"

/// What this crate keeps in the caller's memory.
#[repr(C)]
struct Stream {
    magic: u64,
    this: *const Stream,
    config: *const OlafConfig,
    reader: *mut OlafFeatureReader,
    state: *mut State,
    points: *mut OlafEventPoint,
    snapshot: *mut OlafEventPoint,
    prints: *mut OlafFingerprint,
    totals: OlafFeatureTotals,
    status: c_int,
    latest: [f32; BINS],
}

const _: () = assert!(size_of::<Stream>() <= size_of::<CFeatures>());
const _: () = assert!(align_of::<Stream>() <= align_of::<CFeatures>());

/// The Rust extractors of one live stream.
struct State {
    ep: EpExtractor,
    fp: FpExtractor,
    threshold: usize,
}

/// States not yet freed, so a stream bound again over the memory of an
/// abandoned one can free the old state.
fn live() -> &'static Mutex<BTreeSet<usize>> {
    static LIVE: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());
    &LIVE
}

impl Stream {
    fn free_state(&mut self) {
        if self.state.is_null() {
            return;
        }
        live()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(self.state as usize));
        // SAFETY: state came from Box::into_raw in reset and is freed once.
        drop(unsafe { Box::from_raw(self.state) });
        self.state = ptr::null_mut();
    }

    fn fail(&mut self) -> c_int {
        self.status = OLAF_ERROR;
        self.free_state();
        OLAF_ERROR
    }
}

fn reserve(bytes: &mut usize, count: usize, stride: usize) -> bool {
    match count.checked_mul(stride).and_then(|n| bytes.checked_add(n)) {
        Some(total) => {
            *bytes = total;
            true
        }
        None => false,
    }
}

/// The exact allocation size C reports, or zero for invalid settings.
#[no_mangle]
pub unsafe extern "C" fn olaf_features_bytes(config: *const OlafConfig) -> usize {
    // SAFETY: the caller passes NULL or a live configuration.
    let c = unsafe { config::get(config) };
    if config::ep_error(c).is_some() || config::fp_error(c).is_some() {
        return 0;
    }
    let Some(c) = c else { return 0 };
    let mut bytes = size_of::<CFeatures>();
    if !reserve(
        &mut bytes,
        c.filter_size_time as usize,
        (BINS + 1) * 4 + MASK_BYTES,
    ) || !reserve(
        &mut bytes,
        c.max_event_points as usize,
        2 * size_of::<OlafEventPoint>(),
    ) || !reserve(&mut bytes, c.max_fingerprints, size_of::<OlafFingerprint>())
    {
        return 0;
    }
    bytes
}

/// Binds a stream to `bytes` of caller memory.
#[no_mangle]
pub unsafe extern "C" fn olaf_features_bind(
    memory: *mut c_void,
    bytes: usize,
    config: *const OlafConfig,
    reader: *mut OlafFeatureReader,
) -> *mut c_void {
    // SAFETY: the caller passes NULL or a live configuration.
    let need = unsafe { olaf_features_bytes(config) };
    if need == 0
        || bytes < need
        || memory.is_null()
        || reader.is_null()
        || !(memory as usize).is_multiple_of(align_of::<CFeatures>())
    {
        return ptr::null_mut();
    }
    let s = memory.cast::<Stream>();
    // SAFETY: memory holds at least `need` bytes, more than a Stream, and is
    // aligned for it. Reading the old header only looks for a stream this
    // library bound here before; the state pointer is only used if the live
    // set still holds it.
    unsafe {
        if (*s).magic == MAGIC && ptr::eq((*s).this, s) {
            let old = (*s).state as usize;
            if old != 0
                && live()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(&old)
            {
                (*s).free_state();
            }
        }
        // SAFETY: the config is valid (olaf_features_bytes accepted it).
        let c = &*config;
        let points = memory
            .cast::<u8>()
            .add(size_of::<Stream>())
            .cast::<OlafEventPoint>();
        let snapshot = points.add(c.max_event_points as usize);
        let prints = snapshot
            .add(c.max_event_points as usize)
            .cast::<OlafFingerprint>();
        s.write(Stream {
            magic: MAGIC,
            this: s,
            config,
            reader,
            state: ptr::null_mut(),
            points,
            snapshot,
            prints,
            totals: OlafFeatureTotals::default(),
            status: OLAF_NEED_INPUT,
            latest: [0.0; BINS],
        });
        olaf_features_reset(s.cast(), reader);
    }
    memory
}

/// Binds a stream to C's fixed `Olaf_Feature_Stream` storage.
#[no_mangle]
pub unsafe extern "C" fn olaf_features_init(
    storage: *mut c_void,
    config: *const OlafConfig,
    reader: *mut OlafFeatureReader,
) -> *mut c_void {
    // SAFETY: the caller passes NULL or a live configuration.
    let need = unsafe { olaf_features_bytes(config) };
    if storage.is_null() || reader.is_null() || need == 0 {
        return ptr::null_mut();
    }
    // SAFETY: olaf_features_bytes accepted the configuration, so it is live.
    let c = unsafe { &*config };
    if c.filter_size_time > OLAF_ROWS
        || c.max_event_points > OLAF_POINTS
        || c.max_fingerprints > OLAF_PRINTS
    {
        return ptr::null_mut();
    }
    // SAFETY: an Olaf_Feature_Stream within these capacities is larger than
    // `need` (it also holds C's filter history).
    unsafe { olaf_features_bind(storage, need, config, reader) }
}

/// Discards pending data and totals and starts over with `reader`.
#[no_mangle]
pub unsafe extern "C" fn olaf_features_reset(stream: *mut c_void, reader: *mut OlafFeatureReader) {
    // SAFETY: the caller passes a bound stream.
    let s = unsafe { &mut *stream.cast::<Stream>() };
    s.free_state();
    s.reader = reader;
    s.totals = OlafFeatureTotals::default();
    s.latest = [0.0; BINS];
    if reader.is_null() {
        s.status = OLAF_ERROR;
        return;
    }
    s.status = OLAF_NEED_INPUT;
    // SAFETY: the configuration and the reader outlive the stream.
    let (c, query) = unsafe { ((*s.config).to_core(), (*reader).query) };
    let state = Box::into_raw(Box::new(State {
        ep: EpExtractor::new(&c),
        fp: FpExtractor::new(&c, if query { 4 } else { 2 }),
        threshold: c.event_point_threshold as usize,
    }));
    live()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(state as usize);
    s.state = state;
}

/// One combination pass: the fingerprints go to the caller's span.
fn combine(s: &mut Stream, state: &mut State, batch: &mut OlafFeatureBatch, frame: c_int) {
    state.fp.fingerprints.clear();
    state.fp.extract(&mut state.ep.event_points, frame);
    for (i, f) in state.fp.fingerprints.iter().enumerate() {
        // SAFETY: the span holds maxFingerprints, the extractor's capacity.
        unsafe { s.prints.add(i).write(f.into()) };
    }
    batch.fingerprints = s.prints;
    batch.fingerprint_count = state.fp.fingerprints.len();
    s.totals.fingerprints = state.fp.total_fp_extracted;
    s.totals.fingerprint_overflows = state.fp.overflows;
}

/// Pulls until new peaks, a combination pass or a reader status is ready.
#[no_mangle]
pub unsafe extern "C" fn olaf_features_next(
    stream: *mut c_void,
    batch: *mut OlafFeatureBatch,
) -> c_int {
    if stream.is_null() || batch.is_null() {
        return OLAF_ERROR;
    }
    // SAFETY: the caller passes a bound stream and a batch to fill.
    let (s, batch) = unsafe { (&mut *stream.cast::<Stream>(), &mut *batch) };
    *batch = OlafFeatureBatch {
        peaks: ptr::null(),
        peak_count: 0,
        fingerprints: ptr::null(),
        fingerprint_count: 0,
        combination: ptr::null(),
        combination_count: 0,
    };
    if s.status == OLAF_EOF || s.status == OLAF_ERROR {
        return s.status;
    }
    // SAFETY: the reader outlives the stream (set again by reset).
    let r = unsafe { &mut *s.reader };
    if r.failed || (r.count != 0 && r.frames.is_null()) {
        return s.fail();
    }
    // SAFETY: a stream that has not ended has its state.
    let state = unsafe { &mut *s.state };
    // SAFETY: the configuration outlives the stream.
    let sqrt = unsafe { (*s.config).sqrt_magnitude };
    while r.count != 0 {
        if s.totals.frames == c_int::MAX as usize {
            return s.fail();
        }
        let frame = s.totals.frames as c_int;
        s.totals.frames += 1;
        let previous = state.ep.event_points.len();
        if r.power {
            // SAFETY: a power frame is 512 floats.
            state
                .ep
                .set_input(unsafe { &*r.frames.cast::<[f32; BINS]>() });
            // SAFETY: advancing within the caller's span of frames.
            r.frames = unsafe { r.frames.add(BINS) };
        } else {
            // SAFETY: an FFT frame is 1024 floats.
            let fft = unsafe { std::slice::from_raw_parts(r.frames, 2 * BINS) };
            state.ep.set_input(&power(fft, sqrt));
            // SAFETY: advancing within the caller's span of frames.
            r.frames = unsafe { r.frames.add(2 * BINS) };
        }
        state.ep.extract(frame);
        r.count -= 1;
        s.latest = *state.ep.magnitudes();

        let count = state.ep.event_points.len();
        batch.peak_count = count - previous;
        s.totals.peaks += batch.peak_count;
        s.totals.peak_overflows = state.ep.overflows;
        if count > state.threshold {
            for (i, p) in state.ep.event_points.iter().enumerate() {
                // SAFETY: the snapshot span holds maxEventPoints points.
                unsafe { s.snapshot.add(i).write(p.into()) };
            }
            batch.combination = s.snapshot;
            batch.combination_count = count;
            // SAFETY: previous <= count, within the snapshot.
            batch.peaks = unsafe { s.snapshot.add(previous) };
            combine(s, state, batch, frame);
            return OLAF_READY;
        }
        if batch.peak_count != 0 {
            for (i, p) in state.ep.event_points.iter().enumerate().skip(previous) {
                // SAFETY: the peak span holds maxEventPoints points.
                unsafe { s.points.add(i).write(p.into()) };
            }
            // SAFETY: previous < count, within the peak span.
            batch.peaks = unsafe { s.points.add(previous) };
            return OLAF_READY;
        }
    }
    if !r.closed {
        return OLAF_NEED_INPUT;
    }
    s.status = OLAF_EOF;
    if state.ep.event_points.is_empty() {
        s.free_state();
        return OLAF_EOF;
    }
    // One last combination at the next input tick.
    let frame = s.totals.frames as c_int;
    combine(s, state, batch, frame);
    s.free_state();
    if batch.fingerprint_count != 0 {
        OLAF_READY
    } else {
        OLAF_EOF
    }
}

/// The most recent input spectrum.
#[no_mangle]
pub unsafe extern "C" fn olaf_features_magnitudes(stream: *const c_void) -> *const f32 {
    // SAFETY: the caller passes a bound stream.
    unsafe { (*stream.cast::<Stream>()).latest.as_ptr() }
}

/// The current counters.
#[no_mangle]
pub unsafe extern "C" fn olaf_features_totals(stream: *const c_void) -> *const OlafFeatureTotals {
    // SAFETY: the caller passes a bound stream.
    unsafe { &(*stream.cast::<Stream>()).totals }
}

/// A non-owning `Olaf_Fingerprints` over a batch.
#[no_mangle]
pub unsafe extern "C" fn olaf_features_view(batch: *const OlafFeatureBatch) -> OlafFingerprints {
    // SAFETY: the caller passes a batch filled by olaf_features_next.
    let b = unsafe { &*batch };
    OlafFingerprints {
        fingerprints: b.fingerprints.cast_mut(),
        fingerprint_index: b.fingerprint_count,
    }
}
