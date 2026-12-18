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

//! `olaf rest store|query|has` (`olaf_cli_rest_client.zig`): store and
//! query through one REST endpoint instead of the local database, printing
//! exactly the records `olaf store`, `olaf query` and `olaf has` print.
//! Combining databases is the endpoint's job: this only turns its response
//! envelope back into the local output.

use std::io::Read as _;

use crate::commands::Args;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::has::{self, FragmentResult};
use crate::json::Value;
use crate::log;
use crate::output::{
    self, Alignment, Format, Match, QueryFormat, QueryInfo, QueryStats, StoreSummary,
};
use crate::rest::api::{Answer, Endpoint, Request};
use crate::rest::params::{self, Params};
use crate::rest::{lb, parse_listen, server};
use crate::util::AudioFile;
use crate::zfmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Store,
    Query,
    Has,
}

pub struct Job<'a> {
    pub config: &'a Config,
    /// Base URL of the endpoint, normalized.
    pub url: String,
    pub action: Action,
    pub store_format: Format,
    pub query_format: QueryFormat,
    pub force: bool,
    pub allow_identity_match: bool,
    pub fragmented: bool,
    /// has: the match threshold and the record format (json / text).
    pub threshold: u32,
    pub has_format: Format,
}

/// The endpoint URL: the command's URL argument, else the `olaf rest
/// serve` listening on rest_listen.
pub fn endpoint_url(args: &Args<'_>) -> Result<String> {
    let config = args.config;
    let url = match &args.endpoint {
        Some(e) => e.clone(),
        None => {
            let Some(address) = parse_listen(&config.rest_listen) else {
                log::err(format_args!("config: 'rest_listen' must be host:port or a port (e.g. 127.0.0.1:8920 or 8920), got \"{}\"", config.rest_listen));
                return Err(Error::InvalidConfigValue);
            };
            server::client_url(&address)
        }
    };
    let Some(normalized) = lb::normalize_url(&url) else {
        log::err(format_args!("'{url}' is not an http:// or https:// URL"));
        return Err(Error::InvalidConfigValue);
    };
    Ok(normalized.to_owned())
}

/// Store or query every file through the endpoint, like `olaf store` /
/// `olaf query` do locally (same executor, --threads and failure handling).
pub fn run(files: &[AudioFile], threads: u32, job: &Job<'_>) -> Result<()> {
    let failures = crate::threading::for_each_parallel(
        files,
        threads,
        |f| f.path.as_str(),
        |f, i, n| worker(job, f, i, n),
    );
    if failures > 0 {
        return Err(Error::ProcessingFailed);
    }
    Ok(())
}

fn read_upload(path: &str, max_body: u64, max_mb: u32) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut body = Vec::new();
    file.take(max_body + 1).read_to_end(&mut body)?;
    if body.len() as u64 > max_body {
        log::err(format_args!(
            "{path} is larger than rest_max_body_mb ({max_mb} MB)"
        ));
        return Err(Error::FileTooBig);
    }
    Ok(body)
}

fn worker(job: &Job<'_>, file: &AudioFile, index: usize, total: usize) -> Result<()> {
    let endpoint = match job.action {
        Action::Store => Endpoint::Store,
        Action::Query | Action::Has => Endpoint::Query,
    };
    let p = Params {
        identifier: Some(file.identifier.clone()),
        force: job.force,
        no_identity_match: !job.allow_identity_match,
        fragmented: job.fragmented || job.action == Action::Has,
    };
    let query_string = params::encode_query(endpoint, &p);
    let max_mb = job.config.rest_max_body_mb;
    let body = read_upload(&file.path, u64::from(max_mb) * 1024 * 1024, max_mb)?;
    let (results, summary) = lb::send(
        &job.url,
        &Request {
            endpoint,
            params: p,
            raw_query: &query_string,
            body: &body,
        },
    );
    let ok = first_ok(&results)?;
    match job.action {
        Action::Store => print_store(job, file, index, total, ok),
        Action::Query => print_query(job, file, index, total, ok, summary.as_ref()),
        Action::Has => print_has(job, file, ok, summary.as_ref()),
    }
}

/// The first successful result; when there is none, every failure is
/// logged and the file fails with an error like the local one would.
fn first_ok(results: &[Answer]) -> Result<&Answer> {
    if let Some(r) = results.iter().find(|r| r.ok()) {
        return Ok(r);
    }
    let mut err = Error::RemoteRequestFailed;
    for r in results {
        log::scoped(
            "error",
            "olaf_rest_client",
            format_args!("{}: {}", r.endpoint, r.err.as_deref().unwrap_or("failed")),
        );
        if r.status == 422 {
            err = Error::FFmpegFailed;
        }
        if r.status == 502 {
            err = Error::EndpointUnreachable;
        }
    }
    Err(err)
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::number)
}

/// A number as the endpoint wrote it ("30.000"), to compare offsets exactly.
fn number_text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    match v.get(key)? {
        Value::NumberString(s) => Some(s),
        _ => None,
    }
}

/// `@intFromFloat` (saturating here; Zig's release build is undefined
/// for out-of-range values).
fn int<T: TryFrom<i64> + Default>(x: f64) -> T {
    T::try_from(x as i64).unwrap_or_default()
}

fn print_store(
    job: &Job<'_>,
    file: &AudioFile,
    index: usize,
    total: usize,
    r: &Answer,
) -> Result<()> {
    let data = r.data.as_ref().ok_or(Error::InvalidResponse)?;
    let internal_id: u32 = int(num(data, "internal_id").ok_or(Error::InvalidResponse)?);
    let id = file.identifier.as_bytes();
    if data.get("action").and_then(Value::as_str) == Some("skip") {
        output::write_store_skip(job.store_format, index, total, id, internal_id);
        return Ok(());
    }
    output::write_store_summary(
        job.store_format,
        &StoreSummary {
            index,
            total,
            audio_identifier: id,
            internal_id,
            fingerprints: int(num(data, "fingerprints").unwrap_or(0.0)),
            audio_seconds: num(data, "audio_seconds_exact")
                .or_else(|| num(data, "audio_seconds"))
                .unwrap_or(0.0),
            cpu_seconds: num(data, "cpu_seconds").unwrap_or(0.0),
        },
    );
    Ok(())
}

fn queries(r: &Answer) -> Result<&[Value]> {
    let data = r.data.as_ref().ok_or(Error::InvalidResponse)?;
    let Value::Object(_) = data else {
        return Err(Error::InvalidResponse);
    };
    match data.get("queries") {
        Some(Value::Array(items)) => Ok(items),
        _ => Err(Error::InvalidResponse),
    }
}

fn summary_matches(summary: Option<&Value>) -> &[Value] {
    match summary.and_then(|s| s.get("matches")) {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

fn offset_of(text: &str) -> f32 {
    zfmt::parse_float(text).map_or(0.0, |x| x as f32)
}

/// One CSV block or JSON object per query (per fragment when fragmented),
/// with the matches of the endpoint's summary for that query.
fn print_query(
    job: &Job<'_>,
    file: &AudioFile,
    index: usize,
    total: usize,
    r: &Answer,
    summary: Option<&Value>,
) -> Result<()> {
    let queries = queries(r)?;
    let all = summary_matches(summary);
    for q in queries {
        let offset_text = number_text(q, "query_offset").unwrap_or("0");
        let matches = matches_at(all, offset_text);
        let info = QueryInfo {
            index,
            total,
            path: file.path.as_bytes(),
            offset: offset_of(offset_text),
        };
        match job.query_format {
            QueryFormat::Csv => output::write_query_csv(&info, &matches),
            QueryFormat::Json => output::write_query_json(
                &info,
                &QueryStats {
                    fingerprints: int(num(q, "query_fingerprints").unwrap_or(0.0)),
                    audio_seconds: num(q, "query_duration_seconds_exact")
                        .or_else(|| num(q, "query_duration_seconds"))
                        .unwrap_or(0.0),
                    cpu_seconds: num(q, "search_time_seconds").unwrap_or(0.0),
                },
                &matches,
            )?,
        }
    }
    Ok(())
}

/// `olaf has`'s record, from the fragments of the endpoint's answer and
/// the summary's matches per fragment (tags are read on this machine).
fn print_has(job: &Job<'_>, file: &AudioFile, r: &Answer, summary: Option<&Value>) -> Result<()> {
    let queries = queries(r)?;
    let all = summary_matches(summary);
    let fragments: Vec<FragmentResult> = queries
        .iter()
        .map(|q| {
            let offset_text = number_text(q, "query_offset").unwrap_or("0");
            FragmentResult {
                offset: offset_of(offset_text),
                matches: matches_at(all, offset_text),
            }
        })
        .collect();
    has::report(
        job.has_format,
        file.path.as_bytes(),
        &fragments,
        job.threshold,
    );
    Ok(())
}

/// The summary matches of the query at `offset_text`, in summary order.
fn matches_at(all: &[Value], offset_text: &str) -> Vec<Match> {
    let mut list = Vec::new();
    for m in all {
        let Value::Object(_) = m else { continue };
        if number_text(m, "query_offset").unwrap_or("0") != offset_text {
            continue;
        }
        let f = |key: &str, default: f64| num(m, key).unwrap_or(default);
        let ambiguous = matches!(m.get("ambiguous"), Some(Value::Bool(true)))
            && num(m, "alternative_reference_offset").is_some()
            && num(m, "alternative_score").is_some();
        list.push(Match {
            match_count: int(f("match_count", 0.0)),
            query_start: f("query_start", 0.0) as f32,
            query_stop: f("query_stop", 0.0) as f32,
            path: m
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .as_bytes()
                .to_vec(),
            match_identifier: int(f("match_identifier", 0.0)),
            reference_start: f("reference_start", 0.0) as f32,
            reference_stop: f("reference_stop", 0.0) as f32,
            extended: m.get("time_factor").map(|_| Alignment {
                score: f("score", 0.0),
                time_factor: f("time_factor", 1.0),
                pitch_factor: f("pitch_factor", 1.0),
                reference_offset: f("reference_offset", 0.0),
                coverage: f("coverage", 0.0),
                ambiguous,
                alternative_reference_offset: f("alternative_reference_offset", 0.0),
                alternative_score: f("alternative_score", 0.0),
            }),
        });
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_at_keeps_one_query_in_summary_order() {
        let summary = crate::json::parse_numbers_as_text(
            br#"[{"query_offset":0.000,"match_count":9,"path":"a","match_identifier":1,"query_start":1.500,"query_stop":2.000,"reference_start":3.000,"reference_stop":4.000},
             {"query_offset":30.000,"match_count":8,"path":"b","match_identifier":2,"time_factor":1.1,"pitch_factor":0.97,"reference_offset":-3.5,"ambiguous":true,"alternative_reference_offset":2.25,"alternative_score":0.51,"coverage":0.6,"score":0.55},
             {"query_offset":0.000,"match_count":7,"path":"c","match_identifier":3}, 5]"#,
        )
        .unwrap();
        let Value::Array(all) = summary else { panic!() };
        let at0 = matches_at(&all, "0.000");
        assert_eq!(at0.len(), 2);
        assert_eq!(at0[0].path, b"a");
        assert_eq!(at0[0].query_start, 1.5);
        assert_eq!(at0[0].query_stop, 2.0);
        assert_eq!(at0[0].reference_start, 3.0);
        assert_eq!(at0[0].reference_stop, 4.0);
        assert_eq!(at0[0].match_count, 9);
        assert_eq!(at0[1].path, b"c");
        assert!(at0[0].extended.is_none());
        let at30 = matches_at(&all, "30.000");
        assert_eq!(at30[0].match_identifier, 2);
        let x = at30[0].extended.unwrap();
        assert_eq!(
            (x.time_factor, x.pitch_factor, x.reference_offset),
            (1.1, 0.97, -3.5)
        );
        assert!(x.ambiguous);
        assert_eq!(
            (x.alternative_reference_offset, x.alternative_score),
            (2.25, 0.51)
        );
        assert_eq!((x.coverage, x.score), (0.6, 0.55));
        assert!(matches_at(&all, "60.000").is_empty());
    }

    #[test]
    fn first_ok_maps_failures() {
        let ok = Answer {
            endpoint: "a".into(),
            status: 200,
            data: None,
            err: None,
        };
        let bad = |s| Answer::failure("b", s, "x");
        assert_eq!(first_ok(&[bad(500), ok.clone()]).unwrap().endpoint, "a");
        assert_eq!(
            first_ok(&[bad(500)]).unwrap_err(),
            Error::RemoteRequestFailed
        );
        assert_eq!(
            first_ok(&[bad(422), bad(500)]).unwrap_err(),
            Error::FFmpegFailed
        );
        assert_eq!(
            first_ok(&[bad(422), bad(502)]).unwrap_err(),
            Error::EndpointUnreachable
        );
        assert_eq!(int::<u32>(-1.0), 0);
        assert_eq!(int::<u32>(7.9), 7);
    }
}
