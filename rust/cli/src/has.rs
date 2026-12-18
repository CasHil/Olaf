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

//! `olaf has` (`olaf_cli_has.zig`): is this audio in the database? Each
//! file is queried in fragments; it is a match when the best match reaches
//! the threshold. A match whose reference is an existing absolute path gets
//! its container tags.

use crate::audio::Stream;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::json::{self, Value};
use crate::output::{self, Format, Match};
use crate::session;
use crate::threading;
use crate::util::AudioFile;

/// The matches of one fragment.
pub struct FragmentResult {
    pub offset: f32,
    pub matches: Vec<Match>,
}

pub struct Verdict<'a> {
    pub matched: bool,
    pub best: Option<&'a Match>,
    pub best_offset: f32,
    pub threshold: u32,
    pub fragments_matched: usize,
    pub fragments_total: usize,
}

impl Verdict<'_> {
    pub fn match_count(&self) -> i32 {
        self.best.map_or(0, |b| b.match_count)
    }
}

fn best_of(matches: &[Match]) -> Option<&Match> {
    let mut best: Option<&Match> = None;
    for m in matches {
        if best.is_none_or(|b| m.match_count > b.match_count) {
            best = Some(m);
        }
    }
    best
}

fn reaches(m: &Match, threshold: u32) -> bool {
    u32::try_from(m.match_count).is_ok_and(|c| c >= threshold)
}

pub fn evaluate(fragments: &[FragmentResult], threshold: u32) -> Verdict<'_> {
    let mut best: Option<&Match> = None;
    let mut best_offset = 0f32;
    for f in fragments {
        if let Some(m) = best_of(&f.matches) {
            if best.is_none_or(|b| m.match_count > b.match_count) {
                best = Some(m);
                best_offset = f.offset;
            }
        }
    }
    let matched = best.is_some_and(|b| reaches(b, threshold));
    let mut count = 0;
    if let (true, Some(b)) = (matched, best) {
        count = fragments
            .iter()
            .filter_map(|f| best_of(&f.matches))
            .filter(|m| m.match_identifier == b.match_identifier && reaches(m, threshold))
            .count();
    }
    Verdict {
        matched,
        best,
        best_offset,
        threshold,
        fragments_matched: count,
        fragments_total: fragments.len(),
    }
}

/// Container tags of an existing absolute path, as a JSON object.
pub fn read_tags(path: &[u8]) -> Option<Value> {
    let path = std::str::from_utf8(path).ok()?;
    if !path.starts_with('/') || std::fs::metadata(path).is_err() {
        return None;
    }
    let stream = Stream::file(path, 16000).ok()?;
    let mut object: Vec<(String, Value)> = Vec::new();
    for (k, v) in stream.tags() {
        let key = String::from_utf8_lossy(&k).into_owned();
        let value = Value::String(String::from_utf8_lossy(&v).into_owned());
        match object.iter_mut().find(|(name, _)| *name == key) {
            Some(slot) => slot.1 = value,
            None => object.push((key, value)),
        }
    }
    Some(Value::Object(object))
}

/// One record: a JSON line (with `tags`) or a text line.
pub fn format_record(
    w: &mut Vec<u8>,
    format: Format,
    query_path: &[u8],
    v: &Verdict<'_>,
    tags: Option<&Value>,
) {
    use std::io::Write as _;
    match (format, v.best) {
        (Format::Human | Format::Csv, Some(b)) if v.matched => {
            w.extend_from_slice(query_path);
            w.extend_from_slice(b": match ");
            w.extend_from_slice(&b.path);
            let _ = writeln!(
                w,
                " (match_count {}, {}/{} fragments)",
                v.match_count(),
                v.fragments_matched,
                v.fragments_total
            );
        }
        (Format::Human | Format::Csv, _) => {
            w.extend_from_slice(query_path);
            let _ = writeln!(
                w,
                ": no match (best match_count {} < {})",
                v.match_count(),
                v.threshold
            );
        }
        (Format::Json, best) => {
            w.extend_from_slice(b"{\"query_path\":");
            output::json_string(w, query_path);
            let _ = write!(
                w,
                ",\"match\":{},\"match_count\":{},\"threshold\":{},\"fragments_matched\":{},\"fragments_total\":{},\"reference\":",
                v.matched,
                v.match_count(),
                v.threshold,
                v.fragments_matched,
                v.fragments_total
            );
            match best {
                Some(b) if v.matched => {
                    w.extend_from_slice(b"{\"path\":");
                    output::json_string(w, &b.path);
                    let _ = write!(
                        w,
                        ",\"match_identifier\":{},\"query_offset\":",
                        b.match_identifier
                    );
                    output::c3(w, f64::from(v.best_offset));
                    w.extend_from_slice(b",\"reference_start\":");
                    output::c3(w, f64::from(b.reference_start));
                    w.extend_from_slice(b",\"reference_stop\":");
                    output::c3(w, f64::from(b.reference_stop));
                    w.extend_from_slice(b",\"tags\":");
                    match tags {
                        Some(t) => json::write(w, t),
                        None => w.extend_from_slice(b"null"),
                    }
                    w.push(b'}');
                }
                _ => w.extend_from_slice(b"null"),
            }
            w.extend_from_slice(b"}\n");
        }
    }
}

/// Evaluates, reads the tags of a matched reference and prints the record.
pub fn report(format: Format, query_path: &[u8], fragments: &[FragmentResult], threshold: u32) {
    let v = evaluate(fragments, threshold);
    let tags = match v.best {
        Some(b) if v.matched && format == Format::Json => read_tags(&b.path),
        _ => None,
    };
    let mut w = Vec::new();
    format_record(&mut w, format, query_path, &v, tags.as_ref());
    output::emit_stdout(&w);
}

/// Queries every file in fragments and prints one record per file.
pub fn run_local(
    files: &[AudioFile],
    threads: u32,
    cfg: &Config,
    threshold: u32,
    format: Format,
) -> Result<()> {
    session::prepare_db(cfg, true)?;
    let failures = threading::for_each_parallel(
        files,
        threads,
        |f| f.path.as_str(),
        |file, _, _| {
            let mut results = Vec::new();
            let mut stream = Stream::open(file, cfg)?;
            while let Some(start) = stream.next(cfg)? {
                let (matches, _) = session::query_collect(&mut stream, &file.identifier, cfg, 0)?;
                results.push(FragmentResult {
                    offset: start,
                    matches,
                });
            }
            report(format, file.path.as_bytes(), &results, threshold);
            Ok(())
        },
    );
    if failures > 0 {
        return Err(Error::ProcessingFailed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(count: i32, id: u32) -> Match {
        Match {
            match_count: count,
            query_start: 0.0,
            query_stop: 1.0,
            path: b"/ref.mp3".to_vec(),
            match_identifier: id,
            reference_start: 2.0,
            reference_stop: 3.0,
            extended: None,
        }
    }

    #[test]
    fn evaluate_best_threshold_and_fragments() {
        let f = vec![
            FragmentResult {
                offset: 0.0,
                matches: vec![m(40, 1), m(8, 2)],
            },
            FragmentResult {
                offset: 30.0,
                matches: vec![m(90, 1)],
            },
            FragmentResult {
                offset: 60.0,
                matches: vec![m(25, 2)],
            },
            FragmentResult {
                offset: 90.0,
                matches: vec![],
            },
        ];
        let v = evaluate(&f, 20);
        assert!(v.matched);
        assert_eq!(v.match_count(), 90);
        assert_eq!(v.best_offset, 30.0);
        assert_eq!(v.fragments_matched, 2);
        assert_eq!(v.fragments_total, 4);
        assert!(evaluate(&f, 90).matched);
        assert!(!evaluate(&f, 91).matched);
        let none = evaluate(&[], 20);
        assert!(!none.matched && none.best.is_none() && none.match_count() == 0);
    }

    #[test]
    fn records() {
        let hit_f = vec![FragmentResult {
            offset: 30.0,
            matches: vec![m(50, 7)],
        }];
        let miss_f = vec![FragmentResult {
            offset: 0.0,
            matches: vec![m(9, 7)],
        }];
        let (hit, miss) = (evaluate(&hit_f, 20), evaluate(&miss_f, 20));
        let mut w = Vec::new();
        format_record(&mut w, Format::Json, b"/q \"1\".mp3", &hit, None);
        assert_eq!(
            String::from_utf8(w).unwrap(),
            "{\"query_path\":\"/q \\\"1\\\".mp3\",\"match\":true,\"match_count\":50,\"threshold\":20,\"fragments_matched\":1,\"fragments_total\":1,\"reference\":{\"path\":\"/ref.mp3\",\"match_identifier\":7,\"query_offset\":30.000,\"reference_start\":2.000,\"reference_stop\":3.000,\"tags\":null}}\n"
        );
        let mut w = Vec::new();
        format_record(&mut w, Format::Json, b"/q.mp3", &miss, None);
        assert!(String::from_utf8(w)
            .unwrap()
            .ends_with("\"reference\":null}\n"));
        let mut w = Vec::new();
        format_record(&mut w, Format::Human, b"/q.mp3", &hit, None);
        assert_eq!(
            w,
            b"/q.mp3: match /ref.mp3 (match_count 50, 1/1 fragments)\n"
        );
        let mut w = Vec::new();
        format_record(&mut w, Format::Human, b"/q.mp3", &miss, None);
        assert_eq!(w, b"/q.mp3: no match (best match_count 9 < 20)\n");
    }
}
