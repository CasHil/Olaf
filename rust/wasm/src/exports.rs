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

//! The functions `olaf.wasm` exports and imports. They only convert
//! pointers; [`Module`] does the work.

use core::cell::{Cell, RefCell};
use std::alloc::{alloc, dealloc, Layout};

use olaf::ep_extractor::BINS;
use olaf::matcher::Match;

use crate::{Env, Module};

#[link(wasm_import_module = "env")]
extern "C" {
    fn olaf_fp_matcher_callback(
        match_count: i32,
        query_start: f32,
        query_stop: f32,
        path: *const u8,
        match_identifier: u32,
        reference_start: f32,
        reference_stop: f32,
    );
    fn olaf_spectrum_callback(block_index: i32, magnitudes: *const f32, bins: i32);
    fn olaf_event_point_callback(time_index: i32, frequency_bin: i32, magnitude: f32);
}

/// The JavaScript side.
struct Imports;

impl Env for Imports {
    fn on_match(m: &Match<'_>) {
        // C hands JavaScript a NUL-terminated path.
        let mut path = Vec::with_capacity(m.path.len() + 1);
        path.extend_from_slice(m.path);
        path.push(0);
        // SAFETY: a plain call into JavaScript; `path` outlives it.
        unsafe {
            olaf_fp_matcher_callback(
                m.match_count,
                m.query_start,
                m.query_stop,
                path.as_ptr(),
                m.match_identifier,
                m.reference_start,
                m.reference_stop,
            );
        }
    }

    fn on_spectrum(block_index: i32, magnitudes: &[f32; BINS]) {
        #[expect(
            clippy::cast_possible_wrap,
            clippy::cast_possible_truncation,
            reason = "512 bins"
        )]
        let bins = BINS as i32;
        // SAFETY: JavaScript copies the `bins` floats before returning.
        unsafe { olaf_spectrum_callback(block_index, magnitudes.as_ptr(), bins) }
    }

    fn on_event_point(time_index: i32, frequency_bin: i32, magnitude: f32) {
        // SAFETY: a plain call into JavaScript.
        unsafe { olaf_event_point_callback(time_index, frequency_bin, magnitude) }
    }
}

thread_local! {
    // The module is single-threaded; created on first use, as in C.
    static STATE: RefCell<Option<Module>> = const { RefCell::new(None) };
    static VISUALIZE: Cell<bool> = const { Cell::new(false) };
}

fn with_module<T>(f: impl FnOnce(&mut Module) -> T) -> T {
    STATE.with_borrow_mut(|state| f(state.get_or_insert_with(Module::new::<Imports>)))
}

/// The WASI reactor entry point the loader calls first. Nothing to set up.
#[no_mangle]
pub extern "C" fn _initialize() {}

/// Bytes in front of every `malloc` block: its size, keeping 16-byte
/// alignment as C's `malloc` does.
const HEADER: usize = 16;

/// `malloc` for the loader's buffers.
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

/// Enables (1) or disables (0) the visualisation callbacks.
#[no_mangle]
pub extern "C" fn olaf_wasm_set_visualize(on: i32) {
    VISUALIZE.set(on != 0);
}

/// Writes sample rate, block size, step size and event point latency (in
/// blocks) to `out`.
///
/// # Safety
/// `out` points to four writable `int`s.
#[no_mangle]
pub unsafe extern "C" fn olaf_wasm_describe(out: *mut i32) {
    let grid = with_module(|m| m.describe());
    // SAFETY: the caller provides four ints.
    unsafe { core::ptr::copy_nonoverlapping(grid.as_ptr(), out, grid.len()) }
}

/// Feeds mono 16 kHz samples; returns the current audio block index.
///
/// # Safety
/// `audio` points to `size` readable floats.
#[no_mangle]
pub unsafe extern "C" fn olaf_fingerprint_match(audio: *const f32, size: usize) -> i32 {
    let samples = if size == 0 {
        &[][..]
    } else {
        // SAFETY: the caller provides `size` floats.
        unsafe { core::slice::from_raw_parts(audio, size) }
    };
    let visualize = VISUALIZE.get();
    with_module(|m| m.fingerprint_match::<Imports>(samples, visualize))
}
