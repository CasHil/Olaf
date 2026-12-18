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

//! `olaf_fp_matcher.h`: matches fingerprint batches against the index and
//! reports results to a C callback.

use std::cell::Cell;
use std::ffi::{c_char, c_int};
use std::ptr;
use std::rc::Rc;

use olaf_core::cfmt::fx;
use olaf_core::config::Config;
use olaf_core::matcher::{Match, Matcher};

use crate::cio::{c_bytes, out_bytes};
use crate::config::{self, OlafConfig};
use crate::db::{DbIndex, OlafDb};
use crate::extractors::OlafFingerprints;
use crate::printf;

/// `Olaf_FP_Matcher_Result_Callback`.
pub type ResultCallback =
    Option<unsafe extern "C" fn(c_int, f32, f32, *const c_char, u32, f32, f32)>;

type Report = Box<dyn for<'p> FnMut(&Match<'p>)>;

/// State the result closure shares with the handle.
struct Shared {
    header: Cell<*const c_char>,
    /// An interim report is under way and its header not yet printed.
    header_due: Cell<bool>,
}

impl Shared {
    fn print_due_header(&self) {
        if self.header_due.replace(false) {
            print_header(self.header.get());
        }
    }
}

fn print_header(header: *const c_char) {
    if !header.is_null() {
        // SAFETY: the caller set a NUL-terminated header that outlives the matcher.
        out_bytes(unsafe { c_bytes(header) });
    }
}

/// `Olaf_FP_Matcher`. Fields drop in order: the matcher before the settings
/// it borrows.
pub struct OlafFpMatcher {
    matcher: Matcher<'static, Report>,
    settings: Box<Config>,
    db: *mut OlafDb,
    shared: Rc<Shared>,
    print_interval: c_int,
    last_print_at: c_int,
}

/// The matcher's index, which prints a due interim header before the first
/// metadata lookup, as C prints it before reporting.
struct HeaderIndex<'a> {
    db: DbIndex,
    shared: &'a Shared,
}

impl olaf_core::index::Index for HeaderIndex<'_> {
    fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        self.db.find(start, stop, results)
    }
    fn find_meta_data(&mut self, id: u32) -> Option<olaf_core::meta::Metadata> {
        self.shared.print_due_header();
        self.db.find_meta_data(id)
    }
}

/// A matcher for these settings and index, reporting to `callback`.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_matcher_new(
    config: *mut OlafConfig,
    db: *mut OlafDb,
    callback: ResultCallback,
) -> *mut OlafFpMatcher {
    // SAFETY: the caller passes NULL or a live configuration.
    let c = unsafe { config::get(config) };
    if !config::check(config::matcher_error(c)) {
        return ptr::null_mut();
    }
    let Some(c) = c else { return ptr::null_mut() };
    let settings = Box::new(c.to_core());
    // SAFETY: the box is owned by the handle and dropped after the matcher
    // (field order), so the reference lives as long as the matcher.
    let borrowed: &'static Config = unsafe { &*ptr::from_ref(&*settings) };
    let shared = Rc::new(Shared {
        header: Cell::new(ptr::null()),
        header_due: Cell::new(false),
    });
    let reporter = Rc::clone(&shared);
    let report: Report = Box::new(move |m: &Match<'_>| {
        reporter.print_due_header();
        let mut path = m.path.to_vec();
        path.push(0);
        if let Some(callback) = callback {
            // SAFETY: the caller's callback, with C's arguments.
            unsafe {
                callback(
                    m.match_count,
                    m.query_start,
                    m.query_stop,
                    path.as_ptr().cast(),
                    m.match_identifier,
                    m.reference_start,
                    m.reference_stop,
                );
            }
        }
    });
    Box::into_raw(Box::new(OlafFpMatcher {
        matcher: Matcher::new(borrowed, report),
        print_interval: borrowed.duration_blocks(borrowed.print_result_every),
        settings,
        db,
        shared,
        last_print_at: 0,
    }))
}

/// Matches a batch, prints interim results when due, and clears the batch.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_matcher_match(
    olaf_fp_matcher: *mut OlafFpMatcher,
    olaf_fps: *mut OlafFingerprints,
) {
    // SAFETY: the caller passes a live matcher and batch.
    let (m, fps) = unsafe { (&mut *olaf_fp_matcher, &mut *olaf_fps) };
    // SAFETY: the batch holds fingerprint_index fingerprints.
    let batch = unsafe { fps.to_core() };
    // The core matcher prints interim results on the same condition.
    let interim = batch.last().map(|f| f.time_index3).filter(|&now| {
        m.settings.print_result_every != 0.0 && now - m.last_print_at > m.print_interval
    });
    m.shared.header_due.set(interim.is_some());
    let mut index = HeaderIndex {
        db: DbIndex(m.db),
        shared: &m.shared,
    };
    m.matcher.match_fingerprints(&mut index, &batch);
    // A report with nothing to print still had its header.
    m.shared.print_due_header();
    if let Some(now) = interim {
        m.last_print_at = now;
    }
    fps.fingerprint_index = 0;
}

/// Prints the header set with `olaf_fp_matcher_set_header`, if any.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_matcher_print_header(fp_matcher: *mut OlafFpMatcher) {
    // SAFETY: the caller passes a live matcher.
    print_header(unsafe { (&*fp_matcher).shared.header.get() });
}

/// Prints one result as a CSV line.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_matcher_callback_print_result(
    match_count: c_int,
    query_start: f32,
    query_stop: f32,
    path: *const c_char,
    match_identifier: u32,
    reference_start: f32,
    reference_stop: f32,
) {
    printf!(
        "{match_count}, {}, {}, ",
        fx(query_start, 2),
        fx(query_stop, 2)
    );
    // SAFETY: the matcher passes a NUL-terminated path.
    out_bytes(unsafe { c_bytes(path) });
    printf!(
        ", {match_identifier}, {}, {}\n",
        fx(reference_start, 2),
        fx(reference_stop, 2)
    );
}

/// Reports the best matches, or one empty result.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_matcher_print_results(olaf_fp_matcher: *mut OlafFpMatcher) {
    // SAFETY: the caller passes a live matcher.
    let m = unsafe { &mut *olaf_fp_matcher };
    m.shared.header_due.set(false);
    let mut index = HeaderIndex {
        db: DbIndex(m.db),
        shared: &m.shared,
    };
    m.matcher.print_results(&mut index);
}

/// Frees a matcher.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_matcher_destroy(olaf_fp_matcher: *mut OlafFpMatcher) {
    if !olaf_fp_matcher.is_null() {
        // SAFETY: the pointer came from olaf_fp_matcher_new.
        drop(unsafe { Box::from_raw(olaf_fp_matcher) });
    }
}

/// Sets a header to print before interim results. The string is borrowed.
#[no_mangle]
pub unsafe extern "C" fn olaf_fp_matcher_set_header(
    fp_matcher: *mut OlafFpMatcher,
    header: *const c_char,
) {
    // SAFETY: the caller passes a live matcher.
    unsafe { (&*fp_matcher).shared.header.set(header) };
}
