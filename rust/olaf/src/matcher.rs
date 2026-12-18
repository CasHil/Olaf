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

//! Matches query fingerprints against the index and reports aligned matches
//! (`olaf_fp_matcher.c`).

use crate::cfmt::fx;
use crate::config::Config;
use crate::cprint;
use crate::db::Db;
use crate::fp_extractor::{hash, Fingerprint};
use crate::hash_table::HashTable;
use crate::out;

#[derive(Clone, Copy, Debug)]
struct MatchResult {
    reference_t1: i32,
    query_t1: i32,
    first_reference_t1: i32,
    last_reference_t1: i32,
    match_count: i32,
    frame_runs: u32,
    key: u64,
}

/// Lookup radius for a key. Equal quantised gaps produce crowded triplet
/// ranges, so those search a narrower interval.
pub fn radius(c: &Config, key: u64) -> i32 {
    if c.number_of_eps_per_fp != 3 {
        return c.search_range;
    }
    let first = (key >> 22) & 63;
    let second = (key >> 28) & 63;
    let radius = if first == second {
        c.search_range / 2
    } else {
        c.search_range
    };
    if radius > 1 && ((key >> 14) & 255) < 8 && first < 8 && second < 8 {
        return 1;
    }
    radius
}

/// Accumulated votes for one query.
pub struct Matcher<'a> {
    config: &'a Config,
    results: HashTable<MatchResult>,
    db_results: Vec<u64>,
    max_age: i32,
    print_interval: i32,
    last_print_at: i32,
}

impl<'a> Matcher<'a> {
    /// A matcher with these settings.
    pub fn new(config: &'a Config) -> Matcher<'a> {
        Matcher {
            config,
            results: HashTable::new(),
            db_results: vec![0; config.max_db_collisions],
            max_age: config.duration_blocks(config.keep_matches_for),
            print_interval: config.duration_blocks(config.print_result_every),
            last_print_at: 0,
        }
    }

    fn tally(&mut self, query_t1: i32, reference_t1: i32, id: u32, allow_new: bool) {
        let time_diff = query_t1.wrapping_sub(reference_t1) >> 2;
        let key = ((time_diff as u32 as u64) << 32).wrapping_add(id as u64);
        if let Some(m) = self.results.get_mut(key) {
            if m.frame_runs < 5 && m.query_t1 != query_t1 {
                m.frame_runs += 1;
            }
            m.reference_t1 = reference_t1;
            m.query_t1 = query_t1;
            m.match_count += 1;
            m.first_reference_t1 = m.first_reference_t1.min(reference_t1);
            m.last_reference_t1 = m.last_reference_t1.max(reference_t1);
        } else if allow_new {
            self.results.insert_new(
                key,
                MatchResult {
                    reference_t1,
                    query_t1,
                    first_reference_t1: reference_t1,
                    last_reference_t1: reference_t1,
                    match_count: 1,
                    frame_runs: 1,
                    key,
                },
            );
        }
    }

    fn match_single(&mut self, db: &mut Db, query_t1: u32, key: u64) {
        let range = radius(self.config, key);
        let lo = key.wrapping_sub(range as i64 as u64);
        let hi = key.wrapping_add(range as i64 as u64);
        let mut results = std::mem::take(&mut self.db_results);
        let n = db.find(lo, hi, &mut results);
        let max = self.config.max_db_collisions;
        if self.config.verbose {
            eprintln!("Matched fp hash {key} with database at q t1 {query_t1}, search range {range}.\n\tNumber of results: {n} \n\tMax num results: {max} ");
        }
        if n >= max {
            eprintln!("Expected less results for fp hash {key}, Number of results: {n}, search range {range}, max: {max} ");
        }
        let allow_new = self.config.number_of_eps_per_fp != 3 || n <= 1024;
        for &value in results.iter().take(n.min(max)) {
            let reference_t1 = (value >> 32) as u32;
            let id = value as u32;
            if self.config.verbose {
                let delta = query_t1 as i32 - reference_t1 as i32;
                eprintln!("\taudio id: {id}\n\tref t1: {reference_t1} \n\tdelta qt1-ft1: {delta} ");
            }
            self.tally(query_t1 as i32, reference_t1 as i32, id, allow_new);
        }
        self.db_results = results;
    }

    /// Matches one batch of fingerprints, printing interim results and
    /// forgetting old matches when the settings ask for it.
    pub fn match_fingerprints(&mut self, db: &mut Db, fingerprints: &[Fingerprint]) {
        for f in fingerprints {
            self.match_single(db, f.time_index1 as u32, hash(f));
        }
        let Some(last) = fingerprints.last() else {
            return;
        };
        let now = last.time_index3;
        if self.config.print_result_every != 0.0 && now - self.last_print_at > self.print_interval {
            self.print_results(db);
            self.last_print_at = now;
        }
        if self.config.keep_matches_for != 0.0 {
            let max_age = self.max_age;
            self.results.remove_where(|m| now - m.query_t1 > max_age);
        }
    }

    /// Prints the best matches as CSV, or an empty result.
    pub fn print_results(&mut self, db: &mut Db) {
        let c = self.config;
        let required_runs = if c.number_of_eps_per_fp == 3 {
            3.min(c.min_match_count)
        } else {
            c.min_pair_frame_runs as i32
        };
        let max = c.max_results;
        let mut best: Vec<MatchResult> = Vec::with_capacity(max);
        let by_count = |a: &MatchResult, b: &MatchResult| b.match_count.cmp(&a.match_count);
        for (_, m) in self.results.iter() {
            if m.frame_runs < required_runs as u32 || m.match_count < c.min_match_count {
                continue;
            }
            if best.len() == max {
                // glibc's qsort is a stable merge sort.
                best.sort_by(by_count);
                if m.match_count > best[max - 1].match_count {
                    best[max - 1] = *m;
                }
            } else {
                best.push(*m);
            }
        }
        if !best.is_empty() {
            best.sort_by(by_count);
        }
        let seconds_per_block = c.audio_step_size as f32 / c.audio_sample_rate as f32;
        for m in &best {
            let time_delta = seconds_per_block * (m.query_t1 - m.reference_t1) as f32;
            let reference_start = m.first_reference_t1 as f32 * seconds_per_block;
            let reference_stop = m.last_reference_t1 as f32 * seconds_per_block;
            if reference_stop - reference_start >= c.min_match_time_diff {
                let query_start = m.first_reference_t1 as f32 * seconds_per_block + time_delta;
                let query_stop = m.last_reference_t1 as f32 * seconds_per_block + time_delta;
                let id = m.key as u32;
                let path = db
                    .find_meta_data(id)
                    .map(|row| row.path)
                    .unwrap_or_default();
                print_result(
                    m.match_count,
                    query_start,
                    query_stop,
                    &path,
                    id,
                    reference_start,
                    reference_stop,
                );
            }
        }
        if best.is_empty() {
            print_result(0, 0.0, 0.0, b"", 0, 0.0, 0.0);
        }
    }
}

/// Prints one CSV result line (`olaf_fp_matcher_callback_print_result`).
pub fn print_result(count: i32, qs: f32, qe: f32, path: &[u8], id: u32, rs: f32, re: f32) {
    cprint!("{}, {}, {}, ", count, fx(qs, 2), fx(qe, 2));
    out::write_bytes(path);
    cprint!(", {}, {}, {}\n", id, fx(rs, 2), fx(re, 2));
}
