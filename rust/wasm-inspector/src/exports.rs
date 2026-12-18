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

//! The functions `olaf-inspector.wasm` exports and imports. They only
//! convert pointers; [`Inspector`] and [`match_files`] do the work.

use std::alloc::{alloc, dealloc, Layout};

use crate::{match_files, Env, Inspector, Record};

#[link(wasm_import_module = "env")]
extern "C" {
    fn olaf_inspect_axis(
        hz: *const f64,
        bins: usize,
        sample_rate: i32,
        hop: i32,
        power_exponent: i32,
    );
    fn olaf_inspect_frame(frame: u32, power: *const f32, bins: usize);
    fn olaf_inspect_peak(frame: u32, bin: i32, power: f32);
    fn olaf_inspect_fingerprint(
        key_lo: u32,
        key_hi: u32,
        t1: i32,
        f1: i32,
        t2: i32,
        f2: i32,
        t3: i32,
        f3: i32,
    );
    fn olaf_inspect_result(
        offset: f64,
        time_factor: f64,
        pitch_factor: f64,
        start: f64,
        stop: f64,
        count: u32,
        score: f64,
        ambiguous: i32,
    );
    fn olaf_inspect_evidence(query_fingerprint: u32, reference_fingerprint: u32);
}

/// The JavaScript side.
struct Imports;

impl Env for Imports {
    fn axis(hz: &[f64], sample_rate: i32, hop: i32, power_exponent: i32) {
        // SAFETY: JavaScript copies the frequencies before returning.
        unsafe { olaf_inspect_axis(hz.as_ptr(), hz.len(), sample_rate, hop, power_exponent) }
    }

    fn frame(frame: u32, power: &[f32]) {
        // SAFETY: JavaScript reads the spectrum before returning.
        unsafe { olaf_inspect_frame(frame, power.as_ptr(), power.len()) }
    }

    fn peak(frame: u32, bin: i32, power: f32) {
        // SAFETY: a plain call into JavaScript.
        unsafe { olaf_inspect_peak(frame, bin, power) }
    }

    fn fingerprint(key_lo: u32, key_hi: u32, t1: i32, f1: i32, t2: i32, f2: i32, t3: i32, f3: i32) {
        // SAFETY: a plain call into JavaScript.
        unsafe { olaf_inspect_fingerprint(key_lo, key_hi, t1, f1, t2, f2, t3, f3) }
    }

    fn result(
        offset: f64,
        time_factor: f64,
        pitch_factor: f64,
        start: f64,
        stop: f64,
        count: u32,
        score: f64,
        ambiguous: bool,
    ) {
        // SAFETY: a plain call into JavaScript.
        unsafe {
            olaf_inspect_result(
                offset,
                time_factor,
                pitch_factor,
                start,
                stop,
                count,
                score,
                i32::from(ambiguous),
            );
        }
    }

    fn evidence(query_fingerprint: u32, reference_fingerprint: u32) {
        // SAFETY: a plain call into JavaScript.
        unsafe { olaf_inspect_evidence(query_fingerprint, reference_fingerprint) }
    }
}

/// The WASI reactor entry point the worker calls first. Nothing to set up.
#[no_mangle]
pub extern "C" fn _initialize() {}

/// Bytes in front of every `malloc` block: its size, keeping 16-byte
/// alignment as C's `malloc` does.
const HEADER: usize = 16;

/// `malloc` for the worker's buffers.
#[no_mangle]
pub extern "C" fn malloc(size: usize) -> *mut u8 {
    let Some(total) = size.checked_add(HEADER) else {
        return core::ptr::null_mut();
    };
    let Ok(layout) = Layout::from_size_align(total, HEADER) else {
        return core::ptr::null_mut();
    };
    // SAFETY: `layout` has a non-zero size.
    let block = unsafe { alloc(layout) };
    if block.is_null() {
        return block;
    }
    // SAFETY: the block holds at least HEADER bytes, aligned for a usize.
    #[expect(clippy::cast_ptr_alignment, reason = "the block is 16-byte aligned")]
    unsafe {
        block.cast::<usize>().write(total);
        block.add(HEADER)
    }
}

/// `free` for blocks from [`malloc`].
///
/// # Safety
/// `ptr` is null or came from [`malloc`] and was not freed yet.
#[no_mangle]
pub unsafe extern "C" fn free(ptr: *mut u8) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: `malloc` returned `ptr` HEADER bytes into a block that starts
    // with its total size.
    #[expect(clippy::cast_ptr_alignment, reason = "the block is 16-byte aligned")]
    unsafe {
        let block = ptr.sub(HEADER);
        let total = block.cast::<usize>().read();
        dealloc(block, Layout::from_size_align_unchecked(total, HEADER));
    }
}

/// Starts an analysis for a reference (role 0) or query (role 1). Null on
/// failure.
#[no_mangle]
pub extern "C" fn olaf_inspect_create(strategy: i32, role: i32) -> *mut Inspector {
    Inspector::new::<Imports>(strategy, role)
        .map_or(core::ptr::null_mut(), |i| Box::into_raw(Box::new(i)))
}

/// Consumes `count` mono samples. Zero on error or after finish.
///
/// # Safety
/// `inspector` is null or from [`olaf_inspect_create`] and not destroyed;
/// `samples` points to `count` readable floats.
#[no_mangle]
pub unsafe extern "C" fn olaf_inspect_feed(
    inspector: *mut Inspector,
    samples: *const f32,
    count: usize,
) -> i32 {
    // SAFETY: the caller passes a live inspector or null.
    let Some(inspector) = (unsafe { inspector.as_mut() }) else {
        return 0;
    };
    let samples = if count == 0 || samples.is_null() {
        &[][..]
    } else {
        // SAFETY: the caller provides `count` floats.
        unsafe { core::slice::from_raw_parts(samples, count) }
    };
    i32::from(inspector.feed::<Imports>(samples))
}

/// Flushes delayed frames and pending fingerprints once. Zero on failure.
///
/// # Safety
/// `inspector` is null or from [`olaf_inspect_create`] and not destroyed.
#[no_mangle]
pub unsafe extern "C" fn olaf_inspect_finish(inspector: *mut Inspector) -> i32 {
    // SAFETY: the caller passes a live inspector or null.
    unsafe { inspector.as_mut() }.map_or(0, |i| i32::from(i.finish::<Imports>()))
}

/// Releases an analysis.
///
/// # Safety
/// `inspector` is null or from [`olaf_inspect_create`] and not destroyed.
#[no_mangle]
pub unsafe extern "C" fn olaf_inspect_destroy(inspector: *mut Inspector) {
    if !inspector.is_null() {
        // SAFETY: the inspector came from Box::into_raw.
        drop(unsafe { Box::from_raw(inspector) });
    }
}

/// Matches a query against a reference. The arrays are writable until the
/// call returns. 1 with a match, 0 without, -1 on error.
///
/// # Safety
/// `reference` and `query` point to `nref` and `nquery` writable records.
#[no_mangle]
pub unsafe extern "C" fn olaf_inspect_match(
    strategy: i32,
    reference: *mut Record,
    nref: usize,
    query: *mut Record,
    nquery: usize,
) -> i32 {
    if !(0..=4).contains(&strategy) || reference.is_null() || query.is_null() {
        return -1;
    }
    // SAFETY: the caller provides the records.
    let (reference, query) = unsafe {
        (
            core::slice::from_raw_parts_mut(reference, nref),
            core::slice::from_raw_parts_mut(query, nquery),
        )
    };
    match_files::<Imports>(strategy, reference, query)
}
