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

//! `olaf_gabor_run`: index, delete, cache or query one recording with the
//! Gabor pipeline, against an LMDB index.

use std::io::Write;

use super::{Frontend, GaborConfig, Source};
use crate::config::Config;
use crate::db::Db;
use crate::geometry::{Alignment, AlignmentResult, Geometry, Lookup, Point, INVARIANT};
use crate::log_peaks::LogPeaks;
use crate::meta::{identifier_id, Metadata};

/// What [`run`] does with the fingerprints (`OLAF_RUNNER_MODE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Add them to the index.
    Store,
    /// Remove them from the index.
    Delete,
    /// Match them against the index.
    Query,
    /// Write them to a cache file instead of the index.
    Cache,
}

/// Receives a match, the matched recording's path, and the seconds per hop
/// (`Olaf_Gabor_Callback`).
pub type Report<'a> = dyn FnMut(&AlignmentResult, &[u8], f64) + 'a;

/// Per-run measurements (`Olaf_Gabor_Stats`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Input duration in seconds.
    pub duration: f64,
    /// Process CPU seconds through fingerprint extraction.
    pub cpu: f64,
    /// Emitted fingerprints.
    pub fingerprints: usize,
}

/// Where [`run`] sends its output.
pub enum Settings<'a> {
    /// [`Mode::Store`], [`Mode::Delete`] or [`Mode::Query`] against an index.
    Index(Mode, &'a mut Db),
    /// [`Mode::Cache`]: fingerprints to `cache`, a summary to `meta`.
    Cache(&'a mut dyn Write, &'a mut dyn Write),
}

fn cpu_clock() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &raw mut ts) };
    #[expect(clippy::cast_precision_loss, reason = "C's clock() is a double too")]
    let t = ts.tv_sec as f64 + (ts.tv_nsec / 1000) as f64 / 1e6;
    t
}

/// Best first: score, then count, then the lower identifier.
#[expect(clippy::float_cmp, reason = "as in C")]
fn better(x: &AlignmentResult, y: &AlignmentResult) -> bool {
    if x.score != y.score {
        return x.score > y.score;
    }
    if x.count != y.count {
        return x.count > y.count;
    }
    x.id < y.id
}

/// At most `cap` results between reports. Live, the previous report; for
/// files, the best verified window per recording.
struct Reports {
    window: Vec<AlignmentResult>,
    kept: Vec<AlignmentResult>,
}

impl Reports {
    fn remember(&mut self, cap: usize, x: AlignmentResult) {
        let v = &mut self.kept;
        if let Some(i) = v.iter().position(|r| r.id == x.id) {
            if !better(&x, &v[i]) {
                return;
            }
            v.remove(i);
        }
        if v.len() == cap && !better(&x, &v[cap - 1]) {
            return;
        }
        if v.len() == cap {
            v.pop();
        }
        let pos = v.iter().position(|r| better(&x, r)).unwrap_or(v.len());
        v.insert(pos, x);
    }

    /// Whether `current` continues a reported match. Predictions are compared
    /// at a common local time, as offsets alone drift with the slope.
    fn continuing(&self, current: &AlignmentResult, step: f64) -> bool {
        self.kept.iter().any(|prior| {
            if prior.id != current.id || prior.query_stop < current.query_start {
                return false;
            }
            if prior.query_stop == current.query_stop {
                return true;
            }
            let drift = prior.offset - current.offset
                + (prior.time_factor - current.time_factor) * f64::from(prior.query_stop);
            (drift * step).abs() <= 0.15
                && (prior.time_factor - current.time_factor).abs() <= 0.02
                && crate::gbr::m::log2(prior.pitch_factor / current.pitch_factor).abs()
                    <= 1.0 / 12.0
        })
    }
}

/// The index side of the pipeline (`struct Olaf_Gabor_Sink`).
struct Sink<'a> {
    mode: Mode,
    id: u32,
    db: Option<&'a mut Db>,
    cache: Option<&'a mut dyn Write>,
    alignment: Option<Alignment>,
    fingerprints: usize,
}

impl Sink<'_> {
    fn emit(&mut self, key: u64, frame: u32) -> bool {
        self.fingerprints += 1;
        if let (Some(a), Some(db)) = (self.alignment.as_mut(), self.db.as_deref_mut()) {
            return a.add(db, key, frame);
        }
        if let Some(cache) = self.cache.as_mut() {
            return writeln!(cache, "{key}, {frame}").is_ok();
        }
        let value = (u64::from(frame) << 32) | u64::from(self.id);
        if let Some(db) = self.db.as_deref_mut() {
            if self.mode == Mode::Delete {
                db.delete(&[key], &[value]);
            } else {
                db.store(&[key], &[value]);
            }
        }
        true
    }

    fn deliver(&mut self, r: &AlignmentResult, cb: &mut Report<'_>, step: f64) {
        let meta = self
            .db
            .as_deref_mut()
            .and_then(|db| db.find_meta_data(r.id))
            .unwrap_or_default();
        cb(r, &meta.path, step);
    }

    /// `report`: collect the current alignments; live streams deliver new
    /// matches now, files keep the best and deliver them at the end.
    #[expect(clippy::too_many_arguments, reason = "mirrors the C helper")]
    fn report(
        &mut self,
        g: &GaborConfig,
        c: &Config,
        cb: &mut Report<'_>,
        reports: &mut Reports,
        live: bool,
        frame: i64,
        last: bool,
    ) {
        let step = f64::from(c.audio_step_size) / f64::from(c.audio_sample_rate);
        let Some(alignment) = self.alignment.as_mut() else {
            return;
        };
        #[expect(clippy::cast_sign_loss, reason = "C converts the int to uint32_t")]
        let minimum = c.min_match_count as u32;
        let n = alignment.results_timed(&mut reports.window, step, minimum);
        let mut accepted = Vec::new();
        for i in 0..n {
            let r = reports.window[i];
            #[expect(clippy::cast_sign_loss, reason = "C converts the int to uint32_t")]
            if !g.candidates
                && (r.count < c.min_match_count as u32
                    || (g.strategy == INVARIANT && r.score < g.threshold))
            {
                continue;
            }
            if live {
                // Silence yields no anchors to age the matcher's own state.
                #[expect(clippy::cast_precision_loss, reason = "as in C")]
                if c.keep_matches_for > 0.0
                    && (frame - i64::from(r.query_stop)) as f64 * step
                        > f64::from(c.keep_matches_for)
                {
                    continue;
                }
                if !reports.continuing(&r, step) {
                    self.deliver(&r, cb, step);
                }
                accepted.push(r);
            } else {
                reports.remember(c.max_results, r);
            }
        }
        if live {
            reports.kept = accepted;
        } else if last {
            for r in core::mem::take(&mut reports.kept) {
                self.deliver(&r, cb, step);
            }
        }
    }
}

/// `olaf_gabor_run`: processes mono float PCM from `read`. `path` is the
/// file's name, or `None` for a live stream (stdin or a microphone), which
/// reports matches as they come instead of once at the end. `id` names the
/// recording in the index. A query needs `cb`.
///
/// Returns `None` on failure; abort any open write transaction then.
#[expect(clippy::too_many_lines, reason = "mirrors olaf_gabor_run")]
pub fn run(
    g: &GaborConfig,
    c: &Config,
    read: &mut Source<'_>,
    path: Option<&str>,
    id: &str,
    out: Settings<'_>,
    cb: Option<&mut Report<'_>>,
) -> Option<Stats> {
    if c.audio_sample_rate <= 0 || c.audio_step_size <= 0 {
        return None;
    }
    let (mode, db, cache, meta) = match out {
        Settings::Index(Mode::Cache, _) => return None,
        Settings::Index(mode, db) => (mode, Some(db), None, None),
        Settings::Cache(cache, meta) => (Mode::Cache, None, Some(cache), Some(meta)),
    };
    let mut noop = |_: &AlignmentResult, _: &[u8], _: f64| {};
    let cb: &mut Report<'_> = match cb {
        Some(cb) => cb,
        None if mode == Mode::Query => return None,
        None => &mut noop,
    };
    let start = cpu_clock();
    let mut sink = Sink {
        mode,
        id: identifier_id(id.as_bytes()),
        db,
        cache,
        alignment: None,
        fingerprints: 0,
    };
    let mut front = Frontend::new(
        c.audio_sample_rate,
        c.audio_step_size,
        f64::from(g.bands),
        f64::from(g.low),
        f64::from(g.high),
        f64::from(g.reference),
        false,
    )?;
    if front.bin_count() > 512 {
        return None;
    }
    let mut peaks = LogPeaks::new(
        front.bin_count(),
        c.filter_size_frequency,
        c.filter_size_time,
        c.min_event_point_magnitude,
    )?;
    let mut reports = Reports {
        window: Vec::new(),
        kept: Vec::new(),
    };
    if mode == Mode::Query {
        let mut a = Alignment::new(g.strategy, g.bands, c.search_range)?;
        if g.lookup != Lookup::Broad && !a.set_lookup(g.lookup) {
            return None;
        }
        if c.max_results == 0 {
            return None;
        }
        reports.window = vec![AlignmentResult::default(); c.max_results];
        sink.alignment = Some(a);
    }
    let limit = if sink.alignment.is_some() {
        g.query_triplets
    } else {
        g.index_triplets
    };
    let mut geometry = if g.strategy == INVARIANT && limit != 0 {
        Geometry::invariant(g.bands, limit)
    } else {
        Geometry::new(g.strategy, g.bands)
    }?;
    if let Some(cache) = sink.cache.as_mut() {
        cache.write_all(b"fp_hash, t1\n").ok()?;
    }
    let emit = |sink: &mut Sink<'_>, key: u64, frame: u32| sink.emit(key, frame);
    let mut total: i64 = 0;
    let mut last: i64 = 0;
    let every = if c.print_result_every > 0.0 {
        f64::from(c.print_result_every)
    } else {
        3.0
    };
    let cadence = every * f64::from(c.audio_sample_rate);
    // The matcher's 3750-hop horizon, advanced by half to keep support
    // across adjacent windows.
    let mut next_window: i64 = 3750;
    let live = path.is_none();
    let mut samples = [0.0f32; 2048];
    loop {
        let n = read(&mut samples);
        let count = usize::try_from(n).ok().filter(|&n| n <= 2048)?;
        total += i64::from(n);
        if if count == 0 {
            !front.flush()
        } else {
            !front.feed(&samples[..count])
        } {
            return None;
        }
        while let Some(frame) = front.next() {
            let (index, time) = (frame.frame_index, frame.sample_time);
            let ok = peaks.feed(frame.power, index, &mut |t, b, p| {
                geometry.peak(t, b, p, &mut |k, f, _: &[Point]| emit(&mut sink, k, f))
            });
            if !ok {
                return None;
            }
            if sink.alignment.is_none() {
                continue;
            }
            #[expect(clippy::cast_precision_loss, reason = "as in C")]
            if live && (time - last) as f64 >= cadence {
                sink.report(g, c, cb, &mut reports, true, index, false);
                last = time;
            } else if !live && index >= next_window {
                sink.report(g, c, cb, &mut reports, false, index, false);
                next_window += 1875;
            }
        }
        if front.failed() {
            return None;
        }
        if count == 0 {
            break;
        }
    }
    let flushed = peaks.flush(&mut |t, b, p| {
        geometry.peak(t, b, p, &mut |k, f, _: &[Point]| emit(&mut sink, k, f))
    });
    if !flushed || !geometry.flush(&mut |k, f, _: &[Point]| emit(&mut sink, k, f)) {
        return None;
    }
    #[expect(clippy::cast_precision_loss, reason = "as in C")]
    let duration = total as f64 / f64::from(c.audio_sample_rate);
    let stats = Stats {
        duration,
        cpu: cpu_clock() - start,
        fingerprints: sink.fingerprints,
    };
    if sink.alignment.is_some() {
        sink.report(
            g,
            c,
            cb,
            &mut reports,
            live,
            total / i64::from(c.audio_step_size),
            true,
        );
    } else if let (Some(cache), Some(meta)) = (sink.cache.as_mut(), meta) {
        cache.flush().ok()?;
        write!(
            meta,
            "path={id}\nduration={}\nfingerprints={}\n",
            crate::cfmt::fx(duration, 6),
            stats.fingerprints
        )
        .ok()?;
        meta.flush().ok()?;
    } else if let Some(db) = sink.db.as_deref_mut() {
        if mode == Mode::Delete {
            db.delete_meta_data(sink.id);
        } else {
            #[expect(clippy::cast_possible_truncation, reason = "the C row stores a float")]
            let d = duration as f32;
            db.store_meta_data(
                sink.id,
                &Metadata::new(
                    d,
                    i64::try_from(stats.fingerprints).unwrap_or(i64::MAX),
                    id.as_bytes(),
                ),
            );
        }
    }
    Some(stats)
}
