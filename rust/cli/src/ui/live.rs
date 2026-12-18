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

//! The live page's transport and recent-first matching (`olaf_ui_live.zig`).

use std::cmp::Ordering;
use std::net::TcpStream;

use crate::json::{self, Value};
use crate::rest::api::{Backend, Endpoint, Request};
use crate::rest::http::{Conn, Method, Request as HttpRequest};
use crate::rest::local::Semaphore;
use crate::rest::params::Params;

pub const HTML: &str = include_str!("../../../../targets/cli/ui/olaf_ui_live.html");

const HEADERS: [(&str, &str); 2] = [
    ("content-type", "application/json"),
    ("cache-control", "no-store"),
];

pub fn is_path(path: &str) -> bool {
    path.trim_end_matches('/') == "/ui_live"
}

#[derive(Default)]
struct Ids {
    session: String,
    request: String,
}

type Handled = std::result::Result<bool, &'static str>;

fn respond(
    conn: &mut Conn<TcpStream>,
    req: &mut HttpRequest,
    status: u16,
    ids: &Ids,
    data: Value,
    message: Option<&str>,
    keep: bool,
) -> Handled {
    let body = Value::Object(vec![
        ("session_id".into(), Value::String(ids.session.clone())),
        ("request_id".into(), Value::String(ids.request.clone())),
        ("data".into(), data),
        (
            "error".into(),
            message.map_or(Value::Null, |m| Value::String(m.into())),
        ),
    ]);
    let mut out = Vec::new();
    json::write(&mut out, &body);
    conn.respond(req, status, keep, &HEADERS, &out)?;
    Ok(keep && req.head.keep_alive)
}

pub fn handle(
    conn: &mut Conn<TcpStream>,
    req: &mut HttpRequest,
    backend: &dyn Backend,
    workers: &Semaphore,
    max_bytes: usize,
) -> Handled {
    let method = req.head.method;
    if method == Method::Get || method == Method::Head {
        let headers = [
            ("content-type", "text/html; charset=utf-8"),
            ("cache-control", "no-store"),
        ];
        conn.respond(req, 200, true, &headers, HTML.as_bytes())?;
        return Ok(req.head.keep_alive);
    }
    let mut ids = Ids::default();
    for (name, value) in &req.head.headers {
        if name.eq_ignore_ascii_case("x-olaf-session") {
            ids.session.clone_from(value);
        }
        if name.eq_ignore_ascii_case("x-olaf-request") {
            ids.request.clone_from(value);
        }
    }
    if method != Method::Post {
        return respond(
            conn,
            req,
            405,
            &ids,
            Value::Null,
            Some("use GET or POST"),
            false,
        );
    }
    let media = req.head.content_type.as_deref().unwrap_or("");
    if !media.eq_ignore_ascii_case("audio/wav") {
        return respond(
            conn,
            req,
            415,
            &ids,
            Value::Null,
            Some("send mono PCM16 audio/wav"),
            false,
        );
    }
    let limit = max_bytes.min(44 + 192_000 * 15 * 2);
    if req.head.content_length.is_some_and(|n| n > limit as u64) {
        return respond(
            conn,
            req,
            413,
            &ids,
            Value::Null,
            Some("live window is too large"),
            false,
        );
    }
    conn.write_expect_continue(req)?;
    let Ok(body) = conn.read_body(req, limit) else {
        return respond(
            conn,
            req,
            413,
            &ids,
            Value::Null,
            Some("could not read live window within limit"),
            false,
        );
    };
    let Some(wav) = Wav::parse(&body) else {
        return respond(
            conn,
            req,
            400,
            &ids,
            Value::Null,
            Some("expected a standard mono PCM16 WAV window of at most 15 seconds"),
            true,
        );
    };
    match workers.with(|| answer(backend, &wav)) {
        Ok(data) => respond(conn, req, 200, &ids, data, None, true),
        Err(e) => respond(conn, req, 422, &ids, Value::Null, Some(e), true),
    }
}

/// A mono PCM16 WAV window.
pub struct Wav {
    bytes: Vec<u8>,
    rate: u32,
    frames: usize,
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

impl Wav {
    pub fn parse(b: &[u8]) -> Option<Wav> {
        if b.len() < 46 || &b[0..4] != b"RIFF" || &b[8..16] != b"WAVEfmt " || &b[36..40] != b"data"
        {
            return None;
        }
        let rate = u32_at(b, 24);
        let len = b.len() as u64;
        if !(8000..=192_000).contains(&rate)
            || u64::from(u32_at(b, 4)) != len - 8
            || u32_at(b, 16) != 16
            || u16_at(b, 20) != 1
            || u16_at(b, 22) != 1
            || u32_at(b, 28) != rate * 2
            || u16_at(b, 32) != 2
            || u16_at(b, 34) != 16
            || u64::from(u32_at(b, 40)) != len - 44
            || !(b.len() - 44).is_multiple_of(2)
        {
            return None;
        }
        let frames = (b.len() - 44) / 2;
        if frames > rate as usize * 15 {
            return None;
        }
        Some(Wav {
            bytes: b.to_vec(),
            rate,
            frames,
        })
    }

    fn duration(&self) -> f64 {
        self.frames as f64 / f64::from(self.rate)
    }

    /// The last five seconds.
    fn tail(&self) -> Option<Wav> {
        let frames = self.frames.min(self.rate as usize * 5);
        let mut b = self.bytes[..44].to_vec();
        b.extend_from_slice(&self.bytes[self.bytes.len() - frames * 2..]);
        let riff = u32::try_from(b.len() - 8).ok()?;
        let data = u32::try_from(b.len() - 44).ok()?;
        b[4..8].copy_from_slice(&riff.to_le_bytes());
        b[40..44].copy_from_slice(&data.to_le_bytes());
        Wav::parse(&b)
    }
}

fn num(m: &Value, key: &str) -> f64 {
    m.get(key).and_then(Value::number).unwrap_or(0.0)
}

fn offset(m: &Value) -> f64 {
    num(m, "reference_start") - num(m, "query_start")
}

fn recent(m: &Value) -> bool {
    matches!(m.get("recent"), Some(Value::Bool(true)))
}

/// `a` before `b`: recent first, then match_count, then the later stop.
fn before(a: &Value, b: &Value) -> bool {
    if recent(a) != recent(b) {
        return recent(a);
    }
    if num(a, "match_count") != num(b, "match_count") {
        return num(a, "match_count") > num(b, "match_count");
    }
    num(a, "query_stop") > num(b, "query_stop")
}

fn collect(list: &mut Vec<Value>, matches: &Value, shift: f64, fresh: bool) {
    let Value::Array(items) = matches else { return };
    for item in items {
        let mut m = item.clone();
        let (Some(start), Some(stop)) = (
            m.get("query_start").and_then(Value::number),
            m.get("query_stop").and_then(Value::number),
        ) else {
            continue;
        };
        if !start.is_finite() || !stop.is_finite() || stop - start < 0.75 {
            continue;
        }
        m.put("query_start", Value::Float(start + shift));
        m.put("query_stop", Value::Float(stop + shift));
        m.put("recent", Value::Bool(fresh));
        list.push(m);
    }
}

fn query(backend: &dyn Backend, bytes: &[u8]) -> Result<Value, &'static str> {
    let results = backend.handle(&Request {
        endpoint: Endpoint::Query,
        params: Params {
            identifier: Some("live.wav".into()),
            ..Params::default()
        },
        raw_query: "",
        body: bytes,
    })?;
    let data = match results.first() {
        Some(r) if r.err.is_none() => r.data.as_ref(),
        _ => None,
    }
    .ok_or("QueryFailed")?;
    match data.get("queries") {
        Some(Value::Array(q)) if !q.is_empty() => {
            Ok(q[0].get("matches").cloned().unwrap_or(Value::Null))
        }
        _ => Err("QueryFailed"),
    }
}

fn ranked(tail_matches: &Value, full_matches: &Value, shift: f64) -> Vec<Value> {
    let mut all = Vec::new();
    collect(&mut all, tail_matches, shift, true);
    collect(&mut all, full_matches, 0.0, false);
    all.sort_by(|a, b| {
        if before(a, b) {
            Ordering::Less
        } else if before(b, a) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    let mut kept: Vec<Value> = Vec::new();
    for m in all {
        let duplicate = kept.iter().any(|k| {
            num(k, "match_identifier") == num(&m, "match_identifier")
                && (offset(k) - offset(&m)).abs() <= 0.25
        });
        if !duplicate {
            kept.push(m);
        }
    }
    kept
}

fn answer(backend: &dyn Backend, wav: &Wav) -> Result<Value, &'static str> {
    let tail = wav.tail().ok_or("InvalidWav")?;
    let newest = query(backend, &tail.bytes)?;
    let full = if wav.frames > tail.frames {
        query(backend, &wav.bytes)?
    } else {
        Value::Array(Vec::new())
    };
    let mut matches = ranked(&newest, &full, wav.duration() - tail.duration());
    if let Some(m) = matches.first_mut() {
        let position = offset(m) + wav.duration();
        let (start, duration) = clip_bounds(position);
        m.put("reference_at_end", Value::Float(position));
        m.put("clip_start", Value::Float(start));
        let path = m
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let audio = (duration > 0.0)
            .then(|| crate::audio::preview(Some(&path), &[], start, duration, true))
            .flatten();
        match audio.and_then(|bytes| pcm_duration(&bytes).map(|d| (bytes, d))) {
            Some((bytes, d)) => {
                m.put("audio", Value::String(super::base64(&bytes)));
                // FFmpeg writes a WAV with extra chunks; count its PCM data.
                m.put("clip_duration", Value::Float(d));
            }
            None => {
                m.put("audio", Value::Null);
                m.put(
                    "audio_error",
                    Value::String("Reference audio is unavailable".into()),
                );
            }
        }
    }
    let selected = if matches.is_empty() {
        Value::Null
    } else {
        Value::Integer(0)
    };
    Ok(Value::Object(vec![
        ("query_duration".into(), Value::Float(wav.duration())),
        ("matches".into(), Value::Array(matches)),
        ("selected_index".into(), selected),
    ]))
}

fn clip_bounds(position: f64) -> (f64, f64) {
    let start = (position - 5.0).max(0.0);
    (start, (position + 25.0 - start).max(0.0))
}

fn pcm_duration(b: &[u8]) -> Option<f64> {
    let mut pos = 12;
    while pos + 8 <= b.len() {
        let n = u32_at(b, pos + 4) as usize;
        if &b[pos..pos + 4] == b"data" {
            return Some(n.min(b.len() - pos - 8) as f64 / (44100.0 * 4.0));
        }
        if n > b.len() - pos - 8 {
            break;
        }
        pos += 8 + n + n % 2;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_boundaries() {
        assert_eq!(clip_bounds(2.0), (0.0, 27.0));
        assert_eq!(clip_bounds(20.0), (15.0, 30.0));
        assert_eq!(clip_bounds(-30.0).1, 0.0);
    }

    #[test]
    fn ranking_prefers_recent_evidence() {
        let t = json::parse(br#"[{"match_identifier":2,"match_count":6,"query_start":0,"query_stop":0.75,"reference_start":30},{"match_identifier":3,"query_start":0,"query_stop":0.749}]"#).unwrap();
        let f = json::parse(br#"[{"match_identifier":1,"match_count":100,"query_start":0,"query_stop":9,"reference_start":0},{"match_identifier":2,"match_count":50,"query_start":10,"query_stop":14,"reference_start":30},{"match_identifier":4,"match_count":100,"query_start":0,"query_stop":8,"reference_start":0}]"#).unwrap();
        let r = ranked(&t, &f, 10.0);
        assert_eq!(r.len(), 3);
        assert_eq!(num(&r[0], "match_identifier"), 2.0);
        assert_eq!(num(&r[0], "query_start"), 10.0);
        assert_eq!(offset(&r[0]), 20.0);
        assert_eq!(num(&r[1], "match_identifier"), 1.0);
        assert_eq!(num(&r[2], "match_identifier"), 4.0);
        assert!(recent(&r[0]) && !recent(&r[1]));
    }

    fn wav(rate: u32, frames: usize) -> Vec<u8> {
        let mut b = vec![0u8; 44 + frames * 2];
        b[0..4].copy_from_slice(b"RIFF");
        b[8..16].copy_from_slice(b"WAVEfmt ");
        b[36..40].copy_from_slice(b"data");
        let len = b.len() as u32;
        b[4..8].copy_from_slice(&(len - 8).to_le_bytes());
        b[16..20].copy_from_slice(&16u32.to_le_bytes());
        b[20..22].copy_from_slice(&1u16.to_le_bytes());
        b[22..24].copy_from_slice(&1u16.to_le_bytes());
        b[24..28].copy_from_slice(&rate.to_le_bytes());
        b[28..32].copy_from_slice(&(rate * 2).to_le_bytes());
        b[32..34].copy_from_slice(&2u16.to_le_bytes());
        b[34..36].copy_from_slice(&16u16.to_le_bytes());
        b[40..44].copy_from_slice(&(len - 44).to_le_bytes());
        b
    }

    #[test]
    fn wav_validation_and_tail() {
        let mut b = wav(8000, 8000 * 15);
        let n = b.len();
        b[n - 1] = 77;
        let w = Wav::parse(&b).unwrap();
        assert_eq!(w.duration(), 15.0);
        let t = w.tail().unwrap();
        assert_eq!(t.duration(), 5.0);
        assert_eq!(&t.bytes[44..], &b[n - 80000..]);
        assert!(Wav::parse(&b[..n - 1]).is_none());
        assert!(Wav::parse(&wav(8000, 8000 * 15 + 1)).is_none());
        assert!(Wav::parse(&wav(7999, 10)).is_none());
        assert!(Wav::parse(&wav(192_001, 10)).is_none());
        assert!(Wav::parse(&wav(192_000, 10)).is_some());
        for (at, value) in [
            (0, b'X'),
            (8, b'X'),
            (36, b'X'),
            (16, 17),
            (20, 2),
            (22, 2),
            (28, 0),
            (32, 4),
            (34, 32),
            (40, 0),
            (4, 0),
        ] {
            let mut c = wav(8000, 10);
            c[at] = value;
            assert!(Wav::parse(&c).is_none(), "byte {at}");
        }
        let short = wav(8000, 100);
        assert_eq!(Wav::parse(&short).unwrap().tail().unwrap().frames, 100);
        assert!(is_path("/ui_live/") && !is_path("/ui_lively"));
    }

    #[test]
    fn pcm_durations() {
        let mut b = b"RIFF....WAVE".to_vec();
        b.extend_from_slice(b"LIST\x03\x00\x00\x00abc\x00");
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(44100u32 * 4).to_le_bytes());
        b.extend_from_slice(&vec![0u8; 44100 * 2]);
        assert_eq!(pcm_duration(&b), Some(0.5));
        assert_eq!(pcm_duration(b"RIFF....WAVEjunk\xff\xff\xff\xff"), None);
        assert_eq!(pcm_duration(b"short"), None);
    }
}
