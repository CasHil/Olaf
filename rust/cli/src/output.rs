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

//! Every record the CLI prints (`olaf_cli_output.zig`): store summaries and
//! skip records on standard error, query rows and JSON on standard output,
//! with the shared CSV and JSON escaping.

use std::io::Write as _;

use olaf::cfmt::fx;

use crate::zfmt;

pub const STORE_CSV_HEADER: &str = "action,file_index,file_total,audio_identifier,internal_id,fingerprints,audio_seconds,cpu_seconds,fingerprints_per_second,realtime_factor\n";

pub const QUERY_CSV_HEADER: &str = "query_index, total_queries, query_path, query_offset, match_count, query_start, query_stop, path, match_identifier, reference_start, reference_stop\n";

/// The `--format` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Human,
    Csv,
    Json,
}

/// Query output has no human form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryFormat {
    Csv,
    Json,
}

pub fn needs_csv_quotes(s: &[u8]) -> bool {
    s.iter().any(|b| matches!(b, b',' | b'"' | b'\r' | b'\n'))
}

/// An RFC 4180 field: quoted only when needed, quotes doubled.
pub fn csv_field(w: &mut Vec<u8>, s: &[u8]) {
    if !needs_csv_quotes(s) {
        w.extend_from_slice(s);
        return;
    }
    w.push(b'"');
    for &ch in s {
        if ch == b'"' {
            w.push(b'"');
        }
        w.push(ch);
    }
    w.push(b'"');
}

/// A JSON string of path bytes: valid UTF-8 is copied, other bytes become
/// `\u00XX`, so the output is always valid JSON.
pub fn json_string(w: &mut Vec<u8>, s: &[u8]) {
    w.push(b'"');
    let mut i = 0;
    while i < s.len() {
        let ch = s[i];
        if ch >= 0x80 {
            let n = match ch {
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 0,
            };
            if n > 0 && i + n <= s.len() && std::str::from_utf8(&s[i..i + n]).is_ok() {
                w.extend_from_slice(&s[i..i + n]);
                i += n;
            } else {
                let _ = write!(w, "\\u{ch:0>4x}");
                i += 1;
            }
            continue;
        }
        match ch {
            b'"' => w.extend_from_slice(b"\\\""),
            b'\\' => w.extend_from_slice(b"\\\\"),
            b'\n' => w.extend_from_slice(b"\\n"),
            b'\r' => w.extend_from_slice(b"\\r"),
            b'\t' => w.extend_from_slice(b"\\t"),
            8 => w.extend_from_slice(b"\\b"),
            12 => w.extend_from_slice(b"\\f"),
            0..=0x1f => {
                let _ = write!(w, "\\u{ch:0>4x}");
            }
            _ => w.push(ch),
        }
        i += 1;
    }
    w.push(b'"');
}

/// `printf("%.3f")` of a float.
pub fn c3(w: &mut Vec<u8>, v: f64) {
    let _ = write!(w, "{}", fx(v, 3));
}

/// Writes standard output with one call, after anything the core printed.
pub fn emit_stdout(bytes: &[u8]) {
    olaf::out::write_bytes(bytes);
    olaf::out::flush();
}

/// Writes standard error with one call.
pub fn emit_stderr(bytes: &[u8]) {
    let _ = std::io::stderr().lock().write_all(bytes);
}

/// `print`: text to standard output, flushed.
pub fn print(args: std::fmt::Arguments<'_>) {
    emit_stdout(format!("{args}").as_bytes());
}

#[macro_export]
macro_rules! zprint {
    ($($arg:tt)*) => { $crate::output::print(format_args!($($arg)*)) };
}

pub struct StoreSummary<'a> {
    pub index: usize,
    pub total: usize,
    pub audio_identifier: &'a [u8],
    pub internal_id: u32,
    pub fingerprints: usize,
    pub audio_seconds: f64,
    pub cpu_seconds: f64,
}

/// "index/total" with the index zero-padded to the width of total.
fn write_index(w: &mut Vec<u8>, index: usize, total: usize) {
    let idx = (index + 1).to_string();
    let width = total.to_string().len();
    for _ in idx.len()..width {
        w.push(b'0');
    }
    let _ = write!(w, "{idx}/{total}");
}

pub fn format_store_summary(w: &mut Vec<u8>, format: Format, s: &StoreSummary<'_>) {
    let file_index = s.index + 1;
    let fp_per_second = if s.audio_seconds > 0.0 {
        s.fingerprints as f64 / s.audio_seconds
    } else {
        0.0
    };
    let realtime_factor = if s.cpu_seconds > 0.0 {
        s.audio_seconds / s.cpu_seconds
    } else {
        0.0
    };
    match format {
        Format::Human => {
            write_index(w, s.index, s.total);
            let _ = writeln!(
                w,
                " Stored {} fp's from {}s ({} fp/s) in {}s ({} times realtime)",
                s.fingerprints,
                zfmt::fixed(s.audio_seconds, 1),
                zfmt::fixed(fp_per_second, 0),
                zfmt::fixed(s.cpu_seconds, 3),
                zfmt::fixed(realtime_factor, 0)
            );
        }
        Format::Csv => {
            let _ = write!(w, "store,{file_index},{},", s.total);
            csv_field(w, s.audio_identifier);
            let _ = writeln!(
                w,
                ",{},{},{},{},{},{}",
                s.internal_id,
                s.fingerprints,
                zfmt::fixed(s.audio_seconds, 1),
                zfmt::fixed(s.cpu_seconds, 3),
                zfmt::fixed(fp_per_second, 1),
                zfmt::fixed(realtime_factor, 0)
            );
        }
        Format::Json => {
            let _ = write!(w, "{{\"action\":\"store\",\"file_index\":{file_index},\"file_total\":{},\"audio_identifier\":", s.total);
            json_string(w, s.audio_identifier);
            let _ = writeln!(
                w,
                ",\"internal_id\":{},\"fingerprints\":{},\"audio_seconds\":{},\"cpu_seconds\":{},\"fingerprints_per_second\":{},\"realtime_factor\":{}}}",
                s.internal_id,
                s.fingerprints,
                zfmt::fixed(s.audio_seconds, 1),
                zfmt::fixed(s.cpu_seconds, 3),
                zfmt::fixed(fp_per_second, 1),
                zfmt::fixed(realtime_factor, 0)
            );
        }
    }
}

pub fn write_store_summary(format: Format, s: &StoreSummary<'_>) {
    let mut w = Vec::new();
    format_store_summary(&mut w, format, s);
    emit_stderr(&w);
}

pub fn format_store_skip(
    w: &mut Vec<u8>,
    format: Format,
    index: usize,
    total: usize,
    id: &[u8],
    internal_id: u32,
) {
    match format {
        Format::Human => {
            write_index(w, index, total);
            w.extend_from_slice(b" Skipped (already indexed, use -f to re-store): ");
            w.extend_from_slice(id);
            w.push(b'\n');
        }
        Format::Csv => {
            let _ = write!(w, "skip,{},{total},", index + 1);
            csv_field(w, id);
            let _ = writeln!(w, ",{internal_id},,,,,");
        }
        Format::Json => {
            let _ = write!(w, "{{\"action\":\"skip\",\"file_index\":{},\"file_total\":{total},\"audio_identifier\":", index + 1);
            json_string(w, id);
            let _ = writeln!(w, ",\"internal_id\":{internal_id}}}");
        }
    }
}

pub fn write_store_skip(format: Format, index: usize, total: usize, id: &[u8], internal_id: u32) {
    let mut w = Vec::new();
    format_store_skip(&mut w, format, index, total, id, internal_id);
    emit_stderr(&w);
}

/// One line per deleted file.
pub fn write_delete_record(
    index: usize,
    total: usize,
    id: &[u8],
    deleted: Option<usize>,
    reason: &str,
) {
    let mut w = Vec::new();
    write_index(&mut w, index, total);
    match deleted {
        Some(n) => {
            let _ = write!(w, " Deleted {n} fingerprints: ");
        }
        None => {
            let _ = write!(w, " Nothing to delete ({reason}): ");
        }
    }
    w.extend_from_slice(id);
    w.push(b'\n');
    emit_stderr(&w);
}

/// One match as the core reports it.
#[derive(Clone, Debug, Default)]
pub struct Match {
    pub match_count: i32,
    pub query_start: f32,
    pub query_stop: f32,
    pub path: Vec<u8>,
    pub match_identifier: u32,
    pub reference_start: f32,
    pub reference_stop: f32,
    /// Alignment details, only for Gabor's affine matcher.
    pub extended: Option<Alignment>,
}

#[derive(Clone, Copy, Debug)]
pub struct Alignment {
    pub score: f64,
    pub time_factor: f64,
    pub pitch_factor: f64,
    pub reference_offset: f64,
    pub coverage: f64,
    pub ambiguous: bool,
    pub alternative_reference_offset: f64,
    pub alternative_score: f64,
}

impl Match {
    pub fn from_core(m: &olaf::matcher::Match<'_>) -> Match {
        Match {
            match_count: m.match_count,
            query_start: m.query_start,
            query_stop: m.query_stop,
            path: m.path.to_vec(),
            match_identifier: m.match_identifier,
            reference_start: m.reference_start,
            reference_stop: m.reference_stop,
            extended: None,
        }
    }

    /// The "no results" row.
    pub fn none() -> Match {
        Match::default()
    }
}

/// Which query a row belongs to.
#[derive(Clone, Copy, Debug)]
pub struct QueryInfo<'a> {
    pub index: usize,
    pub total: usize,
    pub path: &'a [u8],
    pub offset: f32,
}

pub fn format_match_row(w: &mut Vec<u8>, q: &QueryInfo<'_>, m: &Match) {
    let _ = write!(w, "{} ,{} ,", q.index + 1, q.total);
    csv_field(w, q.path);
    w.extend_from_slice(b", ");
    c3(w, f64::from(q.offset));
    let _ = write!(w, ", {} ,", m.match_count);
    c3(w, f64::from(m.query_start));
    w.extend_from_slice(b" ,");
    c3(w, f64::from(m.query_stop));
    // RFC 4180 only recognises a quote directly after the separator.
    w.extend_from_slice(if needs_csv_quotes(&m.path) {
        b","
    } else {
        b", "
    });
    csv_field(w, &m.path);
    let _ = write!(w, ", {}, ", m.match_identifier);
    c3(w, f64::from(m.reference_start));
    w.extend_from_slice(b", ");
    c3(w, f64::from(m.reference_stop));
    w.push(b'\n');
}

pub fn write_match_row(q: &QueryInfo<'_>, m: &Match) {
    let mut w = Vec::new();
    format_match_row(&mut w, q, m);
    emit_stdout(&w);
}

/// A query's CSV block for results that did not come from the local core.
#[expect(
    dead_code,
    reason = "used by the REST server and browser UI (PARITY.md phase 7)"
)]
pub fn write_query_csv(q: &QueryInfo<'_>, matches: &[Match]) {
    let mut w = QUERY_CSV_HEADER.as_bytes().to_vec();
    for m in matches {
        format_match_row(&mut w, q, m);
    }
    if matches.is_empty() {
        format_match_row(&mut w, q, &Match::none());
    }
    emit_stdout(&w);
}

#[derive(Clone, Copy, Debug, Default)]
pub struct QueryStats {
    pub fingerprints: usize,
    pub audio_seconds: f64,
    pub cpu_seconds: f64,
}

/// One pretty-printed JSON object per query. Fails for an alignment with
/// non-finite or non-positive factors (`error.InvalidAlignment`).
pub fn format_query_json(
    w: &mut Vec<u8>,
    q: &QueryInfo<'_>,
    stats: &QueryStats,
    matches: &[Match],
) -> Result<(), crate::error::Error> {
    let fp_per_second = if stats.audio_seconds > 0.0 {
        stats.fingerprints as f64 / stats.audio_seconds
    } else {
        0.0
    };
    let realtime_factor = if stats.cpu_seconds > 0.0 {
        stats.audio_seconds / stats.cpu_seconds
    } else {
        0.0
    };
    let _ = write!(
        w,
        "{{\n  \"query_index\": {},\n  \"total_queries\": {},\n  \"query_path\": ",
        q.index + 1,
        q.total
    );
    json_string(w, q.path);
    w.extend_from_slice(b",\n  \"query_offset\": ");
    c3(w, f64::from(q.offset));
    let _ = write!(
        w,
        ",\n  \"query_fingerprints\": {},\n  \"query_duration_seconds\": ",
        stats.fingerprints
    );
    c3(w, stats.audio_seconds);
    w.extend_from_slice(b",\n  \"fingerprints_per_second\": ");
    c3(w, fp_per_second);
    w.extend_from_slice(b",\n  \"search_time_seconds\": ");
    c3(w, stats.cpu_seconds);
    w.extend_from_slice(b",\n  \"realtime_factor\": ");
    c3(w, realtime_factor);
    w.extend_from_slice(b",\n  \"matches\": [");
    for (i, m) in matches.iter().enumerate() {
        let _ = write!(
            w,
            "{}\n    {{\n      \"match_count\": {},\n      \"query_start\": ",
            if i == 0 { "" } else { "," },
            m.match_count
        );
        c3(w, f64::from(m.query_start));
        w.extend_from_slice(b",\n      \"query_stop\": ");
        c3(w, f64::from(m.query_stop));
        w.extend_from_slice(b",\n      \"path\": ");
        json_string(w, &m.path);
        let _ = write!(
            w,
            ",\n      \"match_identifier\": {},\n      \"reference_start\": ",
            m.match_identifier
        );
        c3(w, f64::from(m.reference_start));
        w.extend_from_slice(b",\n      \"reference_stop\": ");
        c3(w, f64::from(m.reference_stop));
        if let Some(a) = &m.extended {
            if !(a.pitch_factor > 0.0 && a.time_factor > 0.0) {
                return Err(crate::error::Error::InvalidAlignment);
            }
            for (name, value) in [
                ("score", a.score),
                ("time_factor", a.time_factor),
                ("pitch_factor", a.pitch_factor),
                ("reference_offset", a.reference_offset),
                ("coverage", a.coverage),
            ] {
                if !value.is_finite() {
                    return Err(crate::error::Error::InvalidAlignment);
                }
                let _ = write!(w, ",\n      \"{name}\": {}", zfmt::shortest(value));
            }
            if a.ambiguous {
                if !a.alternative_reference_offset.is_finite() || !a.alternative_score.is_finite() {
                    return Err(crate::error::Error::InvalidAlignment);
                }
                let _ = write!(
                    w,
                    ",\n      \"ambiguous\": true,\n      \"alternative_reference_offset\": {},\n      \"alternative_score\": {}",
                    zfmt::shortest(a.alternative_reference_offset),
                    zfmt::shortest(a.alternative_score)
                );
            }
            let _ = write!(
                w,
                ",\n      \"pitch_cents\": {},\n      \"inlier_count\": {}",
                zfmt::fixed(1200.0 * a.pitch_factor.log2(), 3),
                m.match_count
            );
        }
        w.extend_from_slice(b"\n    }");
    }
    if !matches.is_empty() {
        w.extend_from_slice(b"\n  ");
    }
    w.extend_from_slice(b"]\n}\n");
    Ok(())
}

pub fn write_query_json(
    q: &QueryInfo<'_>,
    stats: &QueryStats,
    matches: &[Match],
) -> Result<(), crate::error::Error> {
    let mut w = Vec::new();
    format_query_json(&mut w, q, stats, matches)?;
    emit_stdout(&w);
    Ok(())
}
