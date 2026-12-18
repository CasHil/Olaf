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
//! The response envelope (upstream's `olaf_rest_envelope.zig`). Every
//! endpoint, on `olaf rest serve` and on `olaf rest serve-lb`, answers with
//! the same shape: one entry in `results` per database that served the
//! request, plus a `summary` over all of them.
//!
//!   { "ok": true, "endpoint_count": 1, "endpoints_ok": 1,
//!     "results": [ { "endpoint": "local", "ok": true, "status": 200, "data": {...} } ],
//!     "summary": {...} }
//!
//! A failed endpoint has "error" instead of "data". A request that is
//! rejected before any database is asked has no results and a top-level
//! "error". Numbers are kept as written, so a load balancer repeats a node's
//! "1.936" byte for byte.

use std::cmp::Ordering;

use crate::json::{self, Value};
use crate::rest::api::{Answer, Endpoint};

/// HTTP status of a whole response: 200 when any endpoint succeeded, else
/// the status of the first failure.
pub fn status(results: &[Answer]) -> u16 {
    if results.iter().any(Answer::ok) {
        return 200;
    }
    results.first().map_or(500, |r| r.status)
}

fn int(n: usize) -> Value {
    Value::Integer(i64::try_from(n).unwrap_or(i64::MAX))
}

fn string(s: &str) -> Value {
    Value::String(s.to_owned())
}

/// The envelope of `results`, followed by a newline.
pub fn write(
    out: &mut Vec<u8>,
    endpoint: Endpoint,
    results: &[Answer],
    max_matches: Option<usize>,
) {
    let n_ok = results.iter().filter(|r| r.ok()).count();
    let list = results
        .iter()
        .map(|r| {
            let mut o = vec![
                ("endpoint".to_owned(), string(&r.endpoint)),
                ("ok".to_owned(), Value::Bool(r.ok())),
                ("status".to_owned(), int(usize::from(r.status))),
            ];
            match &r.err {
                Some(e) => o.push(("error".to_owned(), string(e))),
                None => o.push(("data".to_owned(), r.data.clone().unwrap_or(Value::Null))),
            }
            Value::Object(o)
        })
        .collect();
    let envelope = Value::Object(vec![
        ("ok".to_owned(), Value::Bool(n_ok > 0)),
        ("endpoint_count".to_owned(), int(results.len())),
        ("endpoints_ok".to_owned(), int(n_ok)),
        ("results".to_owned(), Value::Array(list)),
        (
            "summary".to_owned(),
            summary(endpoint, results, max_matches),
        ),
    ]);
    json::write_pretty(out, &envelope, 0);
    out.push(b'\n');
}

/// A request rejected before any endpoint was asked.
pub fn write_error(out: &mut Vec<u8>, message: &str) {
    let envelope = Value::Object(vec![
        ("ok".to_owned(), Value::Bool(false)),
        ("endpoint_count".to_owned(), int(0)),
        ("endpoints_ok".to_owned(), int(0)),
        ("error".to_owned(), string(message)),
        ("results".to_owned(), Value::Array(vec![])),
        ("summary".to_owned(), Value::Object(vec![])),
    ]);
    json::write_pretty(out, &envelope, 0);
    out.push(b'\n');
}

/// Another instance's envelope, read back (load balancer, CLI client).
pub struct Parsed {
    pub results: Vec<Answer>,
    /// Its top-level "error" (a rejected request).
    pub message: Option<String>,
    pub summary: Option<Value>,
}

/// Reads an envelope; `None` when it is missing or malformed.
pub fn parse(body: &[u8]) -> Option<Parsed> {
    let root = json::parse_numbers_as_text(body).ok()?;
    let Value::Object(_) = root else { return None };
    let message = root.get("error").and_then(Value::as_str).map(str::to_owned);
    let summary = root.get("summary").cloned();
    let Some(Value::Array(list)) = root.get("results") else {
        return None;
    };
    let mut results = Vec::with_capacity(list.len());
    for item in list {
        let Value::Object(_) = item else { return None };
        let endpoint = item.get("endpoint")?.as_str()?.to_owned();
        let status = match item.get("status").and_then(Value::number) {
            // @intFromFloat(clamp(n, 0, 999)): truncates.
            Some(n) => n.clamp(0.0, 999.0) as u16,
            None => 200,
        };
        let err = item
            .get("error")
            .map(|e| e.as_str().unwrap_or("failed").to_owned());
        results.push(Answer {
            endpoint,
            status,
            data: item.get("data").cloned(),
            err,
        });
    }
    Some(Parsed {
        results,
        message,
        summary,
    })
}

pub fn summary(endpoint: Endpoint, results: &[Answer], max_matches: Option<usize>) -> Value {
    match endpoint {
        Endpoint::Store => store_summary(results),
        Endpoint::Query => query_summary(results, max_matches),
        Endpoint::Stats => stats_summary(results),
        Endpoint::Health => health_summary(results),
    }
}

/// Where the audio went: the first endpoint that stored (or skipped) it.
fn store_summary(results: &[Answer]) -> Value {
    let mut o = Value::Object(vec![]);
    if let Some(r) = results.iter().find(|r| r.ok()) {
        o.put("endpoint", string(&r.endpoint));
        if let Some(d @ Value::Object(_)) = &r.data {
            for k in ["action", "audio_identifier", "internal_id"] {
                if let Some(v) = d.get(k) {
                    o.put(k, v.clone());
                }
            }
        }
    }
    o
}

fn field<'a>(v: Option<&'a Value>, name: &str) -> Option<&'a Value> {
    match v? {
        o @ Value::Object(_) => o.get(name),
        _ => None,
    }
}

fn number_of(v: &Value, name: &str) -> Option<f64> {
    field(Some(v), name).and_then(Value::number)
}

/// `a` ranks before `b`: best score first, or highest match_count for
/// matches without a score.
fn better(a: &Value, b: &Value) -> bool {
    let (sa, sb) = (number_of(a, "score"), number_of(b, "score"));
    if sa.is_some() || sb.is_some() {
        let Some(sa) = sa else { return false };
        let Some(sb) = sb else { return true };
        if sa != sb {
            return sa > sb;
        }
    }
    number_of(a, "match_count").unwrap_or(0.0) > number_of(b, "match_count").unwrap_or(0.0)
}

/// All matches of all endpoints (and fragments), each tagged with its
/// endpoint and query offset, best first; the sort is stable. At most
/// `max_matches` are kept per query offset.
fn query_summary(results: &[Answer], max_matches: Option<usize>) -> Value {
    let mut matches: Vec<Value> = Vec::new();
    for r in results.iter().filter(|r| r.ok()) {
        let Some(Value::Array(queries)) = field(r.data.as_ref(), "queries") else {
            continue;
        };
        for q in queries {
            let Some(Value::Array(list)) = field(Some(q), "matches") else {
                continue;
            };
            for m in list {
                let Value::Object(entries) = m else { continue };
                let mut tagged = Value::Object(vec![]);
                tagged.put("endpoint", string(&r.endpoint));
                if let Some(off) = field(Some(q), "query_offset") {
                    tagged.put("query_offset", off.clone());
                }
                for (k, v) in entries {
                    tagged.put(k, v.clone());
                }
                matches.push(tagged);
            }
        }
    }
    matches.sort_by(|a, b| {
        if better(a, b) {
            Ordering::Less
        } else if better(b, a) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    if let Some(max) = max_matches {
        let mut per_query: Vec<(String, usize)> = Vec::new();
        matches.retain(|m| {
            let key = match field(Some(m), "query_offset") {
                Some(Value::NumberString(s)) => s.clone(),
                _ => String::new(),
            };
            let at = match per_query.iter().position(|(k, _)| *k == key) {
                Some(at) => at,
                None => {
                    per_query.push((key, 0));
                    per_query.len() - 1
                }
            };
            if per_query[at].1 >= max {
                return false;
            }
            per_query[at].1 += 1;
            true
        });
    }
    Value::Object(vec![
        ("match_count".to_owned(), int(matches.len())),
        ("matches".to_owned(), Value::Array(matches)),
    ])
}

/// Totals over all databases.
fn stats_summary(results: &[Answer]) -> Value {
    let (mut songs, mut duration, mut fingerprints) = (0f64, 0f64, 0f64);
    for r in results.iter().filter(|r| r.ok()) {
        let d = r.data.as_ref();
        let n = |k| field(d, k).and_then(Value::number).unwrap_or(0.0);
        songs += n("song_count");
        duration += n("total_duration_seconds");
        fingerprints += n("total_fingerprints");
    }
    Value::Object(vec![
        ("song_count".to_owned(), Value::Integer(songs as i64)),
        ("total_duration_seconds".to_owned(), fixed(duration)),
        (
            "total_fingerprints".to_owned(),
            Value::Integer(fingerprints as i64),
        ),
        (
            "avg_fingerprints_per_second".to_owned(),
            fixed(if duration > 0.0 {
                fingerprints / duration
            } else {
                0.0
            }),
        ),
    ])
}

/// "ok" when every endpoint is up, "degraded" when some are, else "down".
fn health_summary(results: &[Answer]) -> Value {
    let n_ok = results.iter().filter(|r| r.ok()).count();
    let s = if !results.is_empty() && n_ok == results.len() {
        "ok"
    } else if n_ok > 0 {
        "degraded"
    } else {
        "down"
    };
    Value::Object(vec![
        ("status".to_owned(), string(s)),
        ("endpoints_ok".to_owned(), int(n_ok)),
        ("endpoints_total".to_owned(), int(results.len())),
    ])
}

/// A number with three decimals, like the CLI's JSON.
pub fn fixed(x: f64) -> Value {
    Value::NumberString(crate::zfmt::fixed(x, 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(text: &str) -> Option<Value> {
        Some(json::parse_numbers_as_text(text.as_bytes()).unwrap())
    }

    fn ok(endpoint: &str, text: &str) -> Answer {
        Answer {
            endpoint: endpoint.into(),
            status: 200,
            data: data(text),
            err: None,
        }
    }

    fn text_of(v: Option<&Value>) -> String {
        let mut out = Vec::new();
        json::write(&mut out, v.unwrap());
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn query_summary_merges_and_sorts_matches_of_all_endpoints() {
        let results = [
            ok(
                "http://a",
                r#"{"queries":[{"query_offset":0.000,"matches":[{"match_count":7,"path":"x"}]}]}"#,
            ),
            Answer::failure("http://b", 502, "connection refused"),
            ok(
                "http://c",
                r#"{"queries":[{"query_offset":30.000,"matches":[{"match_count":12,"path":"y"},{"match_count":3,"path":"z"}]}]}"#,
            ),
        ];
        let mut out = Vec::new();
        write(&mut out, Endpoint::Query, &results, None);
        assert_eq!(status(&results), 200);
        let back = parse(&out).unwrap();
        let s = back.summary.unwrap();
        let Some(Value::Array(matches)) = s.get("matches") else {
            panic!()
        };
        assert_eq!(matches.len(), 3);
        assert_eq!(text_of(matches[0].get("path")), "\"y\"");
        assert_eq!(text_of(matches[0].get("endpoint")), "\"http://c\"");
        assert_eq!(text_of(matches[0].get("query_offset")), "30.000");
        assert_eq!(text_of(matches[2].get("path")), "\"z\"");
        assert_eq!(back.results.len(), 3);
        assert!(!back.results[1].ok());
        assert_eq!(back.results[1].status, 502);
        assert_eq!(back.results, results);
    }

    #[test]
    fn query_summary_keeps_at_most_max_matches_per_query_offset() {
        let results = [
            ok(
                "http://a",
                r#"{"queries":[{"query_offset":0.000,"matches":[{"match_count":9},{"match_count":5}]},{"query_offset":30.000,"matches":[{"match_count":8}]}]}"#,
            ),
            ok(
                "http://b",
                r#"{"queries":[{"query_offset":0.000,"matches":[{"match_count":7},{"match_count":6}]},{"query_offset":30.000,"matches":[{"match_count":1}]}]}"#,
            ),
        ];
        let s = summary(Endpoint::Query, &results, Some(2));
        let Some(Value::Array(matches)) = s.get("matches") else {
            panic!()
        };
        let counts: Vec<String> = matches
            .iter()
            .map(|m| text_of(m.get("match_count")))
            .collect();
        assert_eq!(counts, ["9", "8", "7", "1"]);
        assert_eq!(text_of(s.get("match_count")), "4");
    }

    #[test]
    fn scores_rank_before_counts() {
        let results = [
            ok(
                "a",
                r#"{"queries":[{"query_offset":0,"matches":[{"match_count":99,"score":0.1}]}]}"#,
            ),
            ok(
                "b",
                r#"{"queries":[{"query_offset":0,"matches":[{"match_count":10,"score":0.9,"pitch_factor":1.08}]}]}"#,
            ),
        ];
        let s = summary(Endpoint::Query, &results, Some(1));
        let Some(Value::Array(matches)) = s.get("matches") else {
            panic!()
        };
        assert_eq!(matches.len(), 1);
        assert_eq!(text_of(matches[0].get("endpoint")), "\"b\"");
        assert_eq!(text_of(matches[0].get("pitch_factor")), "1.08");
    }

    #[test]
    fn stats_and_health_summaries() {
        let results = [
            ok(
                "a",
                r#"{"song_count":2,"total_duration_seconds":100.5,"total_fingerprints":1000}"#,
            ),
            ok(
                "b",
                r#"{"song_count":3,"total_duration_seconds":99.5,"total_fingerprints":3000}"#,
            ),
            Answer::failure("c", 502, "down"),
        ];
        let s = summary(Endpoint::Stats, &results, None);
        assert_eq!(
            text_of(Some(&s)),
            r#"{"song_count":5,"total_duration_seconds":200.000,"total_fingerprints":4000,"avg_fingerprints_per_second":20.000}"#
        );
        let health = |r: &[Answer]| text_of(summary(Endpoint::Health, r, None).get("status"));
        assert_eq!(health(&results), "\"degraded\"");
        assert_eq!(health(&results[..2]), "\"ok\"");
        assert_eq!(health(&results[2..]), "\"down\"");
        assert_eq!(status(&results[2..]), 502);
        assert_eq!(status(&[]), 500);
    }

    #[test]
    fn store_summary_takes_the_first_success() {
        let results = [
            Answer::failure("a", 502, "x"),
            ok("b", r#"{"action":"skip","internal_id":7,"other":1}"#),
        ];
        let s = summary(Endpoint::Store, &results, None);
        assert_eq!(
            text_of(Some(&s)),
            r#"{"endpoint":"b","action":"skip","internal_id":7}"#
        );
    }

    #[test]
    fn error_envelope_has_no_results() {
        let mut out = Vec::new();
        write_error(&mut out, "needs an identifier");
        assert_eq!(
            String::from_utf8(out.clone()).unwrap(),
            "{\n  \"ok\": false,\n  \"endpoint_count\": 0,\n  \"endpoints_ok\": 0,\n  \"error\": \"needs an identifier\",\n  \"results\": [],\n  \"summary\": {}\n}\n"
        );
        let back = parse(&out).unwrap();
        assert!(back.results.is_empty());
        assert_eq!(back.message.as_deref(), Some("needs an identifier"));
    }
}
