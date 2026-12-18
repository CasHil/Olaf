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

//! The offline inspector module `olaf-inspector.wasm` (upstream's
//! `src/olaf_wasm_inspector.c`), on the `no_std` core: it analyses whole
//! files with any of the five desktop presets and matches a query file
//! against a reference file, reporting every spectrum, peak, fingerprint,
//! the best alignment and the fingerprints that support it.
//!
//! Built for `wasm32-unknown-unknown`, it has the exports and imports of
//! the C module, so `targets/wasm/inspector/analysis-worker.js` loads it
//! unchanged:
//!
//! * exports `memory`, `_initialize`, `malloc`, `free`,
//!   `olaf_inspect_create`, `olaf_inspect_feed`, `olaf_inspect_finish`,
//!   `olaf_inspect_destroy` and `olaf_inspect_match`;
//! * imports `env.olaf_inspect_axis`, `olaf_inspect_frame`,
//!   `olaf_inspect_peak`, `olaf_inspect_fingerprint`, `olaf_inspect_result`
//!   and `olaf_inspect_evidence`. It needs none of the WASI calls the C
//!   library makes; the worker still offers them.
//!
//! [`Inspector`] and [`match_files`] are the platform-free part, tested on
//! the host; the exported functions only move pointers.

use olaf::config::Config;
use olaf::features::{Features, Status};
use olaf::fp_extractor::hash;
use olaf::gabor::Frontend;
use olaf::geometry::{
    Alignment, AlignmentResult, DbHit, Geometry, Lookup, Point, RangeIndex, INVARIANT, PAIR,
    TRIPLET,
};
use olaf::index::Index;
use olaf::log_peaks::LogPeaks;
use olaf::matcher::{radius, Matcher};
use olaf::meta::Metadata;
use olaf::spectral::Spectral;

/// Where the module's callbacks go: the JavaScript imports in the browser,
/// a recorder in the tests.
pub trait Env {
    /// `olaf_inspect_axis`: band centres in Hz, and the power exponent.
    fn axis(hz: &[f64], sample_rate: i32, hop: i32, power_exponent: i32);
    /// `olaf_inspect_frame`: one spectrum.
    fn frame(frame: u32, power: &[f32]);
    /// `olaf_inspect_peak`.
    fn peak(frame: u32, bin: i32, power: f32);
    /// `olaf_inspect_fingerprint`: the key halves and the members; a pair
    /// has -1 for the third.
    #[expect(clippy::too_many_arguments, reason = "the C import")]
    fn fingerprint(key_lo: u32, key_hi: u32, t1: i32, f1: i32, t2: i32, f2: i32, t3: i32, f3: i32);
    /// `olaf_inspect_result`: the best alignment, in seconds.
    #[expect(clippy::too_many_arguments, reason = "the C import")]
    fn result(
        offset: f64,
        time_factor: f64,
        pitch_factor: f64,
        start: f64,
        stop: f64,
        count: u32,
        score: f64,
        ambiguous: bool,
    );
    /// `olaf_inspect_evidence`: a supporting query and reference fingerprint.
    fn evidence(query_fingerprint: u32, reference_fingerprint: u32);
}

/// The presets, in the numbering of the C module.
pub const FFT_TRIPLET: i32 = 0;
/// See [`FFT_TRIPLET`].
pub const FFT_PAIR: i32 = 1;
/// See [`FFT_TRIPLET`].
pub const GABOR_PAIR: i32 = 2;
/// See [`FFT_TRIPLET`].
pub const GABOR_TRIPLET: i32 = 3;
/// See [`FFT_TRIPLET`].
pub const ROBUST: i32 = 4;

const GABOR_WINDOW: u32 = 3750;

/// The desktop preset settings the browser inspector uses (`preset`).
fn preset(strategy: i32) -> Config {
    let mut c = Config::default_desktop();
    if strategy != FFT_TRIPLET {
        c.search_range = 5;
    }
    if strategy == FFT_PAIR || strategy == GABOR_PAIR {
        c.number_of_eps_per_fp = 2;
    }
    if strategy >= GABOR_PAIR {
        c.filter_size_frequency = if strategy == ROBUST { 13 } else { 9 };
        c.half_filter_size_frequency = c.filter_size_frequency / 2;
        c.min_event_point_magnitude = if strategy == ROBUST { 0.000_01 } else { 0.0001 };
        c.min_frequency_bin = 0;
        if strategy == ROBUST {
            c.filter_size_time = 32;
            c.half_filter_size_time = 16;
        } else {
            c.min_match_count = 32;
        }
    }
    c
}

fn bands_for(strategy: i32) -> i32 {
    if strategy == ROBUST {
        36
    } else {
        24
    }
}

fn geometry_for(strategy: i32) -> i32 {
    match strategy {
        ROBUST => INVARIANT,
        GABOR_PAIR => PAIR,
        _ => TRIPLET,
    }
}

/// A fingerprint's members, reported like `fingerprint_points`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "C's (uint32_t) and (int) casts"
)]
#[expect(clippy::cast_possible_wrap, reason = "C's (int) cast")]
fn fingerprint_points<E: Env>(key: u64, p: &[Point]) {
    let third = p.get(2).filter(|_| p.len() == 3);
    E::fingerprint(
        key as u32,
        (key >> 32) as u32,
        p[0].frame as i32,
        p[0].bin,
        p[1].frame as i32,
        p[1].bin,
        third.map_or(-1, |t| t.frame as i32),
        third.map_or(-1, |t| t.bin),
    );
}

#[expect(clippy::large_enum_variant, reason = "one per file")]
enum Analysis {
    Classic {
        spectral: Spectral,
        features: Box<Features>,
        next_frame: i64,
    },
    Gabor {
        frontend: Frontend,
        peaks: LogPeaks,
        geometry: Geometry,
    },
}

/// The analysis of one file (`struct Olaf_Inspector`).
pub struct Inspector {
    analysis: Analysis,
    strategy: i32,
    closed: bool,
}

/// `log_peak`: report a Gabor peak and hand it to the geometry.
fn log_peak<E: Env>(geometry: &mut Geometry, frame: i64, bin: i32, power: f32) -> bool {
    let Ok(f) = u32::try_from(frame) else {
        return false;
    };
    if frame >= i64::from(i32::MAX) {
        return false;
    }
    E::peak(f, bin, power);
    geometry.peak(frame, bin, power, &mut |key, _, p: &[Point]| {
        fingerprint_points::<E>(key, p);
        true
    })
}

/// `classic_features`: drain the FFT feature stream after one spectrum, or
/// after the end of input.
#[expect(clippy::cast_sign_loss, reason = "C's (uint32_t) cast")]
fn classic_features<E: Env>(
    features: &mut Features,
    triple: bool,
    power: Option<&[f32; olaf::ep_extractor::BINS]>,
) -> bool {
    match power {
        Some(p) => features.push(p),
        None => features.close(),
    }
    let status = loop {
        let status = features.next();
        if status != Status::Ready {
            break status;
        }
        for p in features.peaks() {
            E::peak(p.time_index as u32, p.frequency_bin, p.magnitude);
        }
        for f in features.fingerprints() {
            let key = hash(f);
            #[expect(clippy::cast_possible_truncation, reason = "the key halves")]
            E::fingerprint(
                key as u32,
                (key >> 32) as u32,
                f.time_index1,
                f.frequency_bin1,
                f.time_index2,
                f.frequency_bin2,
                if triple { f.time_index3 } else { -1 },
                if triple { f.frequency_bin3 } else { -1 },
            );
        }
    };
    status
        == if power.is_some() {
            Status::NeedInput
        } else {
            Status::Eof
        }
}

impl Inspector {
    /// `olaf_inspect_create`: an analysis for a reference (role 0) or a
    /// query (role 1). `None` for an unknown preset or role.
    #[must_use]
    pub fn new<E: Env>(strategy: i32, role: i32) -> Option<Inspector> {
        if !(FFT_TRIPLET..=ROBUST).contains(&strategy) || !(0..=1).contains(&role) {
            return None;
        }
        let c = preset(strategy);
        let (sample_rate, hop) = (c.audio_sample_rate, c.audio_step_size);
        let analysis = if strategy >= GABOR_PAIR {
            let bands = bands_for(strategy);
            let frontend = Frontend::new(
                sample_rate,
                hop,
                f64::from(bands),
                100.0,
                4000.0,
                440.0,
                false,
            )?;
            let peaks = LogPeaks::new(
                frontend.bin_count(),
                c.filter_size_frequency,
                c.filter_size_time,
                c.min_event_point_magnitude,
            )?;
            let geometry = if strategy == ROBUST {
                Geometry::invariant(bands, if role == 0 { 2 } else { 5 })
            } else {
                Geometry::new(geometry_for(strategy), bands)
            }?;
            E::axis(frontend.frequencies(), sample_rate, hop, 10);
            Analysis::Gabor {
                frontend,
                peaks,
                geometry,
            }
        } else {
            let spectral = Spectral::new(usize::try_from(hop).ok()?, false)?;
            let mut features = Box::new(Features::new(&c, role != 0));
            features.keep_peaks();
            let hz: Vec<f64> = (0..512u32)
                .map(|i| f64::from(i) * f64::from(sample_rate) / 1024.0)
                .collect();
            E::axis(&hz, sample_rate, hop, 10);
            Analysis::Classic {
                spectral,
                features,
                next_frame: 0,
            }
        };
        Some(Inspector {
            analysis,
            strategy,
            closed: false,
        })
    }

    /// `drain`: report and analyse every ready frame.
    fn drain<E: Env>(&mut self) -> bool {
        let triple = self.strategy == FFT_TRIPLET;
        match &mut self.analysis {
            Analysis::Gabor {
                frontend,
                peaks,
                geometry,
            } => {
                while let Some(f) = frontend.next() {
                    let Ok(frame) = u32::try_from(f.frame_index) else {
                        return false;
                    };
                    if f.frame_index >= i64::from(i32::MAX) {
                        return false;
                    }
                    E::frame(frame, f.power);
                    if !peaks.feed(f.power, f.frame_index, &mut |t, b, p| {
                        log_peak::<E>(geometry, t, b, p)
                    }) {
                        return false;
                    }
                }
                !frontend.failed()
            }
            Analysis::Classic {
                spectral,
                features,
                next_frame,
            } => {
                while let Some(power) = spectral.next() {
                    let Ok(frame) = u32::try_from(*next_frame) else {
                        return false;
                    };
                    if *next_frame >= i64::from(i32::MAX) {
                        return false;
                    }
                    *next_frame += 1;
                    E::frame(frame, power);
                    if !classic_features::<E>(features, triple, Some(power)) {
                        return false;
                    }
                }
                true
            }
        }
    }

    /// `olaf_inspect_feed`: consumes mono samples. `false` on error or after
    /// [`Self::finish`]; the analysis then stays closed.
    pub fn feed<E: Env>(&mut self, samples: &[f32]) -> bool {
        if self.closed {
            return false;
        }
        let fed = match &mut self.analysis {
            Analysis::Gabor { frontend, .. } => frontend.feed(samples),
            Analysis::Classic { spectral, .. } => spectral.feed(samples),
        };
        let ok = fed && self.drain::<E>();
        if !ok {
            self.closed = true;
        }
        ok
    }

    /// `olaf_inspect_finish`: flushes delayed frames and pending
    /// fingerprints, once.
    pub fn finish<E: Env>(&mut self) -> bool {
        if self.closed {
            return false;
        }
        self.closed = true;
        let flushed = match &mut self.analysis {
            Analysis::Gabor { frontend, .. } => frontend.flush(),
            Analysis::Classic { spectral, .. } => {
                spectral.flush();
                true
            }
        };
        if !flushed || !self.drain::<E>() {
            return false;
        }
        let triple = self.strategy == FFT_TRIPLET;
        match &mut self.analysis {
            Analysis::Gabor {
                peaks, geometry, ..
            } => {
                peaks.flush(&mut |t, b, p| log_peak::<E>(geometry, t, b, p))
                    && geometry.flush(&mut |key, _, p: &[Point]| {
                        fingerprint_points::<E>(key, p);
                        true
                    })
            }
            Analysis::Classic { features, .. } => classic_features::<E>(features, triple, None),
        }
    }
}

/// One fingerprint as the worker passes it (`struct Olaf_Inspector_Record`):
/// the key halves, the anchor frame and the fingerprint's index.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub low: u32,
    pub high: u32,
    pub frame: u32,
    pub id: u32,
}

impl Record {
    fn key(self) -> u64 {
        (u64::from(self.high) << 32) | u64::from(self.low)
    }
}

/// The posting value of a reference fingerprint, packed like the desktop
/// index: frame above, recording 1 below.
fn occurrence(frame: u32) -> u64 {
    (u64::from(frame) << 32) | 1
}

/// The reference fingerprints sorted by key, frame and index: the
/// temporary index of one match (`Olaf_DB` in the C module).
struct Table<'a>(&'a [Record]);

impl Table<'_> {
    /// The first record at or after (`key`, `frame`).
    fn lower_bound(&self, key: u64, frame: u32) -> usize {
        self.0
            .partition_point(|r| r.key() < key || (r.key() == key && r.frame < frame))
    }
}

impl RangeIndex for Table<'_> {
    fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize> {
        let mut n = 0;
        for r in self.0[self.lower_bound(lo, 0)..]
            .iter()
            .take_while(|r| r.key() <= hi)
        {
            if n == out.len() {
                return Some(n + 1);
            }
            out[n] = DbHit {
                key: r.key(),
                value: occurrence(r.frame),
            };
            n += 1;
        }
        Some(n)
    }
}

impl Index for Table<'_> {
    fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        let hits = self.0[self.lower_bound(start, 0)..]
            .iter()
            .take_while(|r| r.key() <= stop);
        let mut n = 0;
        for (slot, r) in results.iter_mut().zip(hits) {
            *slot = occurrence(r.frame);
            n += 1;
        }
        n
    }

    fn find_meta_data(&mut self, _id: u32) -> Option<Metadata> {
        // C fills a zeroed row.
        Some(Metadata::default())
    }
}

/// `match_classic`: the best fixed offset of the FFT presets, and the
/// query and reference fingerprints in its offset cell.
fn match_classic<E: Env>(c: &Config, db: &[Record], query: &[Record]) -> i32 {
    // (count, offset, start, stop) of the best result.
    let mut best: (i32, f32, f32, f32) = (0, 0.0, 0.0, 0.0);
    let mut table = Table(db);
    {
        let mut matcher = Matcher::new(c, |m: &olaf::matcher::Match<'_>| {
            if m.match_count > best.0 {
                best = (
                    m.match_count,
                    m.reference_start - m.query_start,
                    m.query_start,
                    m.query_stop,
                );
            }
        });
        for q in query {
            matcher.match_single_fingerprint(&mut table, q.frame, q.key());
        }
        matcher.print_results(&mut table);
    }
    let (count, offset, start, stop) = best;
    if count == 0 {
        return 0;
    }
    #[expect(clippy::cast_sign_loss, reason = "a positive count")]
    E::result(
        f64::from(offset),
        1.0,
        1.0,
        f64::from(start),
        f64::from(stop),
        count as u32,
        f64::from(count),
        false,
    );
    // Recover only the votes in the winning offset cell, with the lookup and
    // occurrence limit of the classic matcher.
    let seconds_per_hop = f64::from(c.audio_step_size) / f64::from(c.audio_sample_rate);
    #[expect(clippy::cast_possible_truncation, reason = "C's llround")]
    let cell = -(olaf::gbr::m::round(f64::from(offset) / seconds_per_hop) as i64) >> 2;
    for q in query {
        let key = q.key();
        #[expect(clippy::cast_sign_loss, reason = "C's (uint64_t) cast")]
        let range = i64::from(radius(c, key)) as u64;
        let first = table.lower_bound(key.wrapping_sub(range), 0);
        for r in db[first..].iter().take(c.max_db_collisions) {
            if r.key() > key.wrapping_add(range) {
                break;
            }
            if (i64::from(q.frame) - i64::from(r.frame)) >> 2 == cell {
                E::evidence(q.id, r.id);
            }
        }
    }
    1
}

/// The best Gabor alignment so far and the links that support it.
struct GaborBest {
    fit: AlignmentResult,
    links: Vec<(u32, u32)>,
}

/// `gabor_snapshot`: keep the current best alignment if it beats `best`.
fn gabor_snapshot(
    alignment: &mut Alignment,
    db: &[Record],
    best: &mut GaborBest,
    step: f64,
    minimum: u32,
    affine: bool,
) {
    let mut r = [AlignmentResult::default()];
    let n = alignment.results_timed(&mut r, step, minimum);
    let r = r[0];
    #[expect(clippy::float_cmp, reason = "as in C")]
    if n == 0
        || r.count < minimum
        || (affine && r.score < 0.05)
        || r.score < best.fit.score
        || (r.score == best.fit.score && r.count <= best.fit.count)
    {
        return;
    }
    best.fit = r;
    best.links.clear();
    let capacity = r.count as usize;
    let table = Table(db);
    alignment.evidence(&r, &mut |query, key, frame| {
        let i = table.lower_bound(key, frame);
        if let Some(found) = db.get(i) {
            if best.links.len() < capacity && found.key() == key && found.frame == frame {
                best.links.push((query, found.id));
            }
        }
    });
}

/// `match_gabor`: the best alignment of the Gabor presets.
fn match_gabor<E: Env>(c: &Config, strategy: i32, db: &[Record], query: &mut [Record]) -> i32 {
    let affine = strategy == ROBUST;
    let step = f64::from(c.audio_step_size) / f64::from(c.audio_sample_rate);
    #[expect(clippy::cast_sign_loss, reason = "C's (uint32_t) cast")]
    let minimum = c.min_match_count as u32;
    let Some(mut alignment) =
        Alignment::new(geometry_for(strategy), bands_for(strategy), c.search_range)
    else {
        return -1;
    };
    if affine && !alignment.set_lookup(Lookup::Adaptive) {
        return -1;
    }
    let mut best = GaborBest {
        fit: AlignmentResult::default(),
        links: Vec::new(),
    };
    let mut table = Table(db);
    query.sort_unstable_by_key(|q| (q.frame, q.id));
    let mut window = GABOR_WINDOW;
    for q in query.iter() {
        if q.frame >= window {
            gabor_snapshot(&mut alignment, db, &mut best, step, minimum, affine);
            window = (q.frame / (GABOR_WINDOW / 2) + 1) * (GABOR_WINDOW / 2);
        }
        if !alignment.add_traced(&mut table, q.key(), q.frame, q.id) {
            return -1;
        }
    }
    gabor_snapshot(&mut alignment, db, &mut best, step, minimum, affine);
    if best.fit.count == 0 {
        return 0;
    }
    let r = best.fit;
    E::result(
        r.offset * step,
        r.time_factor,
        r.pitch_factor,
        f64::from(r.query_start) * step,
        f64::from(r.query_stop) * step,
        r.count,
        r.score,
        r.ambiguous,
    );
    for &(q, reference) in &best.links {
        E::evidence(q, reference);
    }
    1
}

/// `olaf_inspect_match`: matches a query file's fingerprints against a
/// reference file's. Both slices are reordered. Returns 1 with a match, 0
/// without, -1 on error.
pub fn match_files<E: Env>(strategy: i32, reference: &mut [Record], query: &mut [Record]) -> i32 {
    if !(FFT_TRIPLET..=ROBUST).contains(&strategy) {
        return -1;
    }
    if reference.is_empty() || query.is_empty() {
        return 0;
    }
    let c = preset(strategy);
    reference.sort_unstable_by_key(|r| (r.key(), r.frame, r.id));
    let mut unique = 1;
    for i in 1..reference.len() {
        let (prev, next) = (reference[unique - 1], reference[i]);
        if prev.frame != next.frame || prev.key() != next.key() {
            reference[unique] = next;
            unique += 1;
        }
    }
    let db = &reference[..unique];
    if strategy < GABOR_PAIR {
        match_classic::<E>(&c, db, query)
    } else {
        match_gabor::<E>(&c, strategy, db, query)
    }
}

#[cfg(target_arch = "wasm32")]
mod exports;

#[cfg(test)]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "test data"
)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::string::String;

    thread_local! {
        static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static RECORDS: RefCell<Vec<Record>> = const { RefCell::new(Vec::new()) };
    }

    struct Recorder;

    fn call(s: String) {
        CALLS.with_borrow_mut(|c| c.push(s));
    }

    impl Env for Recorder {
        fn axis(hz: &[f64], sample_rate: i32, hop: i32, power_exponent: i32) {
            call(format!(
                "axis {} {:.3} {:.3} {sample_rate} {hop} {power_exponent}",
                hz.len(),
                hz[0],
                hz[hz.len() - 1]
            ));
        }
        fn frame(frame: u32, power: &[f32]) {
            call(format!("frame {frame} {}", power.len()));
        }
        fn peak(frame: u32, bin: i32, _: f32) {
            call(format!("peak {frame} {bin}"));
        }
        fn fingerprint(
            key_lo: u32,
            key_hi: u32,
            t1: i32,
            _: i32,
            t2: i32,
            _: i32,
            t3: i32,
            _: i32,
        ) {
            call(format!("fp {t1} {t2} {t3}"));
            RECORDS.with_borrow_mut(|r| {
                let id = u32::try_from(r.len()).unwrap();
                r.push(Record {
                    low: key_lo,
                    high: key_hi,
                    frame: u32::try_from(t1).unwrap(),
                    id,
                });
            });
        }
        fn result(
            offset: f64,
            time_factor: f64,
            pitch_factor: f64,
            _: f64,
            _: f64,
            count: u32,
            _: f64,
            ambiguous: bool,
        ) {
            call(format!(
                "result {offset:.2} {time_factor:.3} {pitch_factor:.3} {count} {ambiguous}"
            ));
        }
        fn evidence(q: u32, r: u32) {
            call(format!("evidence {q} {r}"));
        }
    }

    fn take() -> (Vec<String>, Vec<Record>) {
        (
            CALLS.with_borrow_mut(core::mem::take),
            RECORDS.with_borrow_mut(core::mem::take),
        )
    }

    /// A fixture, decoded by ffmpeg to mono 16 kHz floats.
    fn fixture(name: &str) -> Vec<f32> {
        let ogg = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures")
            .join(format!("{name}.ogg"));
        let out = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-loglevel", "error", "-i"])
            .arg(&ogg)
            .args(["-ac", "1", "-ar", "16000", "-f", "f32le", "-"])
            .output()
            .expect("run ffmpeg");
        assert!(out.status.success(), "ffmpeg failed on {name}");
        out.stdout
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect()
    }

    fn analyze(strategy: i32, role: i32, samples: &[f32]) -> (Vec<String>, Vec<Record>) {
        let mut i = Inspector::new::<Recorder>(strategy, role).unwrap();
        for chunk in samples.chunks(8192) {
            assert!(i.feed::<Recorder>(chunk));
        }
        assert!(i.finish::<Recorder>());
        assert!(
            !i.finish::<Recorder>() && !i.feed::<Recorder>(&[0.0]),
            "closed"
        );
        take()
    }

    #[test]
    fn rejects_unknown_presets_and_roles() {
        assert!(Inspector::new::<Recorder>(-1, 0).is_none());
        assert!(Inspector::new::<Recorder>(5, 0).is_none());
        assert!(Inspector::new::<Recorder>(0, 2).is_none());
        assert!(Inspector::new::<Recorder>(0, -1).is_none());
        assert_eq!(
            match_files::<Recorder>(5, &mut [Record::default()], &mut [Record::default()]),
            -1
        );
        assert_eq!(
            match_files::<Recorder>(-1, &mut [Record::default()], &mut [Record::default()]),
            -1
        );
        assert_eq!(
            match_files::<Recorder>(0, &mut [], &mut [Record::default()]),
            0
        );
        assert_eq!(
            match_files::<Recorder>(0, &mut [Record::default()], &mut []),
            0
        );
        take();
    }

    #[test]
    fn every_preset_reports_its_analysis_and_matches_an_excerpt() {
        let reference = fixture("drese-midi");
        // An excerpt from 5 s on.
        let query = reference[5 * 16000..15 * 16000].to_vec();
        for strategy in FFT_TRIPLET..=ROBUST {
            let (calls, mut refs) = analyze(strategy, 0, &reference);
            let gabor = strategy >= GABOR_PAIR;
            let axis = &calls[0];
            if gabor {
                assert!(
                    axis.starts_with("axis ") && axis.ends_with(" 16000 128 10"),
                    "{axis}"
                );
            } else {
                assert_eq!(axis, "axis 512 0.000 7984.375 16000 128 10");
            }
            let frames = calls.iter().filter(|c| c.starts_with("frame")).count();
            assert!(
                (20 * 16000 / 128 - 8..=20 * 16000 / 128 + 1).contains(&frames),
                "{strategy}: {frames} frames"
            );
            assert!(calls.iter().any(|c| c.starts_with("peak")));
            let triple = strategy == FFT_TRIPLET || strategy == GABOR_TRIPLET || strategy == ROBUST;
            let fps: Vec<&String> = calls.iter().filter(|c| c.starts_with("fp")).collect();
            assert!(!fps.is_empty(), "{strategy}");
            assert!(
                fps.iter().all(|f| f.ends_with(" -1") != triple),
                "{strategy}"
            );
            let (_, mut query_records) = analyze(strategy, 1, &query);
            assert_eq!(
                match_files::<Recorder>(strategy, &mut refs, &mut query_records),
                1,
                "{strategy}"
            );
            let (calls, _) = take();
            let result = &calls[0];
            assert!(
                result.starts_with("result 5.00 1.000 1.000 ")
                    || result.starts_with("result 4.99")
                    || result.starts_with("result 5.01"),
                "{strategy}: {result}"
            );
            assert!(
                calls[1..].iter().all(|c| c.starts_with("evidence")) && calls.len() > 1,
                "{strategy}"
            );
            // No match against silence-free noise.
            let noise: Vec<f32> = (0..10 * 16000u32)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 16) as f32 / 65536.0 - 0.5)
                .collect();
            let (_, mut noise_records) = analyze(strategy, 1, &noise);
            if !noise_records.is_empty() {
                assert_eq!(
                    match_files::<Recorder>(strategy, &mut refs, &mut noise_records),
                    0,
                    "{strategy}"
                );
            }
            take();
        }
    }

    #[test]
    fn duplicate_reference_records_count_once() {
        let r = Record {
            low: 5,
            high: 0,
            frame: 3,
            id: 0,
        };
        let mut refs = [
            r,
            Record { id: 1, ..r },
            Record {
                frame: 4,
                id: 2,
                ..r
            },
        ];
        let mut q = [Record {
            frame: 3,
            id: 0,
            ..r
        }];
        assert_eq!(match_files::<Recorder>(GABOR_PAIR, &mut refs, &mut q), 0);
        // Sorted, and the duplicate of (key 5, frame 3) dropped from the front.
        assert_eq!(
            refs[..2],
            [
                r,
                Record {
                    frame: 4,
                    id: 2,
                    ..r
                }
            ]
        );
        let mut out = [DbHit::default(); 1];
        let unique = [
            r,
            Record {
                frame: 4,
                id: 2,
                ..r
            },
        ];
        assert_eq!(
            Table(&unique).range(5, 5, &mut out),
            Some(2),
            "more than fit"
        );
        assert_eq!(Table(&unique).range(6, 9, &mut out), Some(0));
        let mut found = [0u64; 4];
        assert_eq!(Table(&unique).find(0, 5, &mut found), 2);
        assert_eq!(found[..2], [occurrence(3), occurrence(4)]);
        take();
    }
}
