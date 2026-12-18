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

//! Optional web page for `olaf rest serve` (config `rest_ui`, off by
//! default; `olaf_ui.zig`), plugged into the REST server as an extension.
//!
//!   GET  /ui        the upload form
//!   POST /ui        multipart/form-data with the audio in field "audio":
//!                   one self-contained results page with the query, its
//!                   matches and base64 AAC clips aligned to the query start
//!   GET  /ui_live   live microphone monitor
//!   POST /ui_live   PCM16 WAV window -> recent-first JSON matches
//!
//! Clips are cut with FFmpeg from the upload and from the reference paths
//! the query reports (the database metadata, never the client).

mod live;

use std::net::TcpStream;
use std::time::Instant;

use crate::json::{self, Value};
use crate::rest::api::{Backend, Endpoint, Request};
use crate::rest::envelope;
use crate::rest::http::{BodyError, Conn, Method, Request as HttpRequest};
use crate::rest::local::Semaphore;
use crate::rest::params::Params;
use crate::rest::server::{Extension, Options, Scope};

// The pages are upstream's own (targets/cli/ui/).
pub const UPLOAD_HTML: &str = include_str!("../../../../targets/cli/ui/olaf_ui_upload.html");
pub const RESULTS_HTML: &str = include_str!("../../../../targets/cli/ui/olaf_ui_results.html");

/// Replaced by the page data in RESULTS_HTML (a JSON string, so the
/// unrendered template is still valid).
pub const PLACEHOLDER: &str = "\"__OLAF_DATA__\"";

const HTML_HEADERS: [(&str, &str); 2] = [
    ("content-type", "text/html; charset=utf-8"),
    // Results pages carry the audio; do not keep them around.
    ("cache-control", "no-store"),
];

type Handled = std::result::Result<Option<bool>, &'static str>;

struct Ui<'a> {
    backend: &'a dyn Backend,
    max_body_bytes: usize,
    log_label: String,
    workers: Semaphore,
}

/// The /ui extension for a server with `opts`, answering with `backend`.
pub fn extension<'a>(
    backend: &'a dyn Backend,
    opts: &Options<'_>,
    workers: u32,
) -> Box<dyn Extension + 'a> {
    Box::new(Ui {
        backend,
        max_body_bytes: opts.max_body_bytes,
        log_label: opts.log_label.clone(),
        workers: Semaphore::new(workers),
    })
}

/// True for the /ui path (a trailing slash is ignored).
pub fn is_ui_path(path: &str) -> bool {
    path.trim_end_matches('/') == "/ui"
}

/// A rendered page and the summary its request is logged with.
pub struct Page {
    pub status: u16,
    pub html: Vec<u8>,
    pub summary: String,
}

impl Extension for Ui<'_> {
    fn handle(&self, conn: &mut Conn<TcpStream>, req: &mut HttpRequest) -> Handled {
        let target = &req.head.target;
        let path = &target[..target.find('?').unwrap_or(target.len())];
        if live::is_path(path) {
            return live::handle(conn, req, self.backend, &self.workers, self.max_body_bytes)
                .map(Some);
        }
        if !is_ui_path(path) {
            return Ok(None);
        }
        let start = Instant::now();
        let method = req.head.method;
        if method == Method::Get || method == Method::Head {
            conn.respond(req, 200, true, &HTML_HEADERS, UPLOAD_HTML.as_bytes())?;
            return Ok(Some(req.head.keep_alive));
        }
        if method != Method::Post {
            // Any body is not read: close the connection.
            conn.respond(req, 405, false, &[], b"/ui expects GET or POST\n")?;
            return Ok(Some(false));
        }
        let content_type = req.head.content_type.clone();
        let too_large = format!(
            "the upload is larger than rest_max_body_mb ({} bytes)",
            self.max_body_bytes
        );
        if req
            .head
            .content_length
            .is_some_and(|len| len > self.max_body_bytes as u64)
        {
            return respond_page(conn, req, &error_page(413, &too_large), false).map(Some);
        }
        if conn.write_expect_continue(req).is_err() {
            return Ok(Some(false));
        }
        let body = match conn.read_body(req, self.max_body_bytes) {
            Ok(b) => b,
            // Chunked upload over the limit: the rest is not read.
            Err(BodyError::TooLong) => {
                return respond_page(conn, req, &error_page(413, &too_large), false).map(Some);
            }
            Err(BodyError::Failed) => return Ok(Some(false)),
        };
        let page = self.answer(content_type.as_deref(), &body);
        let keep = respond_page(conn, req, &page, true)?;
        Scope::Rest.info(format_args!(
            "{}POST /ui {} KB -> {} in {} ms: {}",
            self.log_label,
            body.len().div_ceil(1024),
            page.status,
            start.elapsed().as_millis(),
            page.summary
        ));
        Ok(Some(keep))
    }
}

fn respond_page(
    conn: &mut Conn<TcpStream>,
    req: &mut HttpRequest,
    page: &Page,
    keep_alive: bool,
) -> std::result::Result<bool, &'static str> {
    conn.respond(req, page.status, keep_alive, &HTML_HEADERS, &page.html)?;
    Ok(keep_alive && req.head.keep_alive)
}

impl Ui<'_> {
    /// Query the uploaded file and render the results page. Failures render
    /// the same page with an error message.
    fn answer(&self, content_type: Option<&str>, body: &[u8]) -> Page {
        let Some(boundary) = boundary_of(content_type.unwrap_or("")) else {
            return error_page(
                400,
                "send the audio as multipart/form-data (field \"audio\")",
            );
        };
        let Ok(file) = file_part(body, boundary.as_bytes(), b"audio") else {
            return error_page(400, "no audio file in the upload");
        };
        if file.data.is_empty() {
            return error_page(400, "the uploaded file is empty");
        }
        let name = if file.filename.is_empty() {
            "upload".to_owned()
        } else {
            String::from_utf8_lossy(file.filename).into_owned()
        };
        let request = Request {
            endpoint: Endpoint::Query,
            params: Params {
                identifier: Some(name.clone()),
                ..Params::default()
            },
            raw_query: "",
            body: file.data,
        };
        let results = match self.backend.handle(&request) {
            Ok(r) => r,
            Err(e) => return error_page(500, e),
        };
        let r = &results[0];
        if let Some(message) = &r.err {
            return error_page(r.status, message);
        }
        let mut q = match r.data.as_ref().and_then(|d| d.get("queries")) {
            Some(Value::Array(items)) if !items.is_empty() => items[0].clone(),
            _ => return error_page(500, "InvalidResponse"),
        };
        let duration = q
            .get("query_duration_seconds_exact")
            .and_then(Value::number)
            .or_else(|| q.get("query_duration_seconds").and_then(Value::number))
            .unwrap_or(0.0);
        // The matches go in the page once, next to the query.
        let mut matches = visible_matches(q.get("matches").unwrap_or(&Value::Null));
        if let Value::Object(entries) = &mut q {
            entries.retain(|(k, _)| k != "matches");
        }
        q.put("name", Value::String(name));
        q.put("duration", envelope::fixed(duration));

        let data = self.workers.with(|| {
            let query_audio = upload_clip(file.data, duration);
            for m in &mut matches {
                add_clip(m, duration);
            }
            vec![
                ("query".to_owned(), q),
                ("query_audio".to_owned(), query_audio),
                ("matches".to_owned(), Value::Array(matches.clone())),
                ("error".to_owned(), Value::Null),
            ]
        });
        let n = matches.len();
        Page {
            status: 200,
            html: render(&Value::Object(data)),
            summary: format!("{n} match{}", if n == 1 { "" } else { "es" }),
        }
    }
}

/// Presentation-only threshold: drop short or malformed spans before
/// cutting clips.
fn visible_matches(value: &Value) -> Vec<Value> {
    let Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|m| {
            let (Some(start), Some(stop)) = (
                m.get("query_start").and_then(Value::number),
                m.get("query_stop").and_then(Value::number),
            ) else {
                return false;
            };
            start.is_finite() && stop.is_finite() && stop - start >= 0.75
        })
        .cloned()
        .collect()
}

fn upload_clip(upload: &[u8], duration: f64) -> Value {
    crate::audio::preview(None, upload, 0.0, duration, false)
        .map_or(Value::Null, |clip| Value::String(base64(&clip)))
}

/// Adds the match's clip, aligned to the query start: the reference from
/// reference_start - query_start for the query duration, after `lead`
/// seconds of silence when that is before the start of the reference.
fn add_clip(m: &mut Value, duration: f64) {
    let reference_start = m
        .get("reference_start")
        .and_then(Value::number)
        .unwrap_or(0.0);
    let query_start = m.get("query_start").and_then(Value::number).unwrap_or(0.0);
    let offset = reference_start - query_start;
    let lead = (-offset).max(0.0);
    m.put("offset", envelope::fixed(offset));
    m.put("lead", envelope::fixed(lead));
    let path = m
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let mut audio = Value::Null;
    if !path.is_empty() && duration - lead > 0.0 {
        if std::fs::metadata(&path).is_err() {
            // Stored with an explicit identifier: the database records
            // that identifier, not the file.
            m.put("audio_error", Value::String(format!("no audio file at '{path}': items stored with an explicit identifier only record that identifier, not the file")));
            m.put("audio", Value::Null);
            return;
        }
        match crate::audio::preview(Some(&path), &[], offset.max(0.0), duration - lead, false) {
            Some(clip) => audio = Value::String(base64(&clip)),
            None => m.put(
                "audio_error",
                Value::String(format!("could not read the reference audio at {path}")),
            ),
        }
    }
    m.put("audio", audio);
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The results page showing only `message`.
pub fn error_page(status: u16, message: &str) -> Page {
    let data = Value::Object(vec![(
        "error".to_owned(),
        Value::String(message.to_owned()),
    )]);
    Page {
        status,
        html: render(&data),
        summary: message.to_owned(),
    }
}

/// RESULTS_HTML with `data` in place of the placeholder. Every '<' is
/// written as \u003c, so no path can end the script element.
pub fn render(data: &Value) -> Vec<u8> {
    let mut text = Vec::new();
    json::write(&mut text, data);
    let at = RESULTS_HTML.find(PLACEHOLDER).unwrap_or(RESULTS_HTML.len());
    let mut out = RESULTS_HTML.as_bytes()[..at].to_vec();
    for &b in &text {
        if b == b'<' {
            out.extend_from_slice(b"\\u003c");
        } else {
            out.push(b);
        }
    }
    out.extend_from_slice(
        RESULTS_HTML[at..]
            .strip_prefix(PLACEHOLDER)
            .unwrap_or("")
            .as_bytes(),
    );
    out
}

// multipart/form-data

/// The boundary of a multipart/form-data content type.
pub fn boundary_of(content_type: &str) -> Option<String> {
    let mut it = content_type.split(';');
    let media = it.next().unwrap_or("").trim_matches([' ', '\t']);
    if !media.eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    for param in it {
        let p = param.trim_matches([' ', '\t']);
        let Some(eq) = p.find('=') else { continue };
        if !p[..eq].eq_ignore_ascii_case("boundary") {
            continue;
        }
        let value = unquote(&p[eq + 1..]);
        return (!value.is_empty()).then(|| value.to_owned());
    }
    None
}

pub struct FilePart<'a> {
    /// As sent by the browser (the base name); empty when absent.
    pub filename: &'a [u8],
    pub data: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub enum MultipartError {
    Malformed,
    NoFilePart,
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

/// The part of form field `field` in a multipart body.
pub fn file_part<'a>(
    body: &'a [u8],
    boundary: &[u8],
    field: &[u8],
) -> Result<FilePart<'a>, MultipartError> {
    // RFC 2046: boundaries are at most 70 characters (Zig's 80-byte buffer).
    if boundary.len() + 4 > 80 {
        return Err(MultipartError::Malformed);
    }
    let mut delim = b"\r\n--".to_vec();
    delim.extend_from_slice(boundary);
    // The first delimiter may start the body without the preceding CRLF.
    let mut pos = if body.starts_with(&delim[2..]) {
        delim.len() - 2
    } else {
        find(body, &delim, 0).ok_or(MultipartError::Malformed)? + delim.len()
    };
    loop {
        // After a delimiter: "--" ends the body, else CRLF and a part.
        if body[pos..].starts_with(b"--") {
            return Err(MultipartError::NoFilePart);
        }
        if !body[pos..].starts_with(b"\r\n") {
            return Err(MultipartError::Malformed);
        }
        let headers_start = pos + 2;
        let headers_end =
            find(body, b"\r\n\r\n", headers_start).ok_or(MultipartError::Malformed)?;
        let data_start = headers_end + 4;
        let data_end = find(body, &delim, data_start).ok_or(MultipartError::Malformed)?;
        for line in split_crlf(&body[headers_start..headers_end]) {
            let Some(colon) = line.iter().position(|&b| b == b':') else {
                continue;
            };
            let name = crate::rest::http::trim(&line[..colon], b" \t");
            if !name.eq_ignore_ascii_case(b"content-disposition") {
                continue;
            }
            let disposition = &line[colon + 1..];
            let Some(n) = disposition_param(disposition, b"name") else {
                continue;
            };
            if n != field {
                continue;
            }
            return Ok(FilePart {
                filename: disposition_param(disposition, b"filename").unwrap_or(b""),
                data: &body[data_start..data_end],
            });
        }
        pos = data_end + delim.len();
    }
}

fn split_crlf(mut s: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    while let Some(i) = find(s, b"\r\n", 0) {
        lines.push(&s[..i]);
        s = &s[i + 2..];
    }
    lines.push(s);
    lines
}

/// A parameter of a Content-Disposition value: `form-data; name="audio"`.
/// Quoted values may contain ';'.
fn disposition_param<'a>(d: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let pos = |from: usize, c: u8| {
        d[from.min(d.len())..]
            .iter()
            .position(|&b| b == c)
            .map(|i| i + from)
    };
    let mut i = pos(0, b';')?;
    while i < d.len() {
        i += 1;
        while i < d.len() && matches!(d[i], b' ' | b'\t') {
            i += 1;
        }
        let eq = pos(i, b'=')?;
        let name = crate::rest::http::trim(&d[i..eq], b" \t");
        let value;
        if eq + 1 < d.len() && d[eq + 1] == b'"' {
            let close = pos(eq + 2, b'"')?;
            value = &d[eq + 2..close];
            i = pos(close, b';').unwrap_or(d.len());
        } else {
            let end = pos(eq, b';').unwrap_or(d.len());
            value = crate::rest::http::trim(&d[eq + 1..end], b" \t");
            i = end;
        }
        if name.eq_ignore_ascii_case(key) {
            return Some(value);
        }
    }
    None
}

fn unquote(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries() {
        assert_eq!(
            boundary_of("multipart/form-data; boundary=----abc").as_deref(),
            Some("----abc")
        );
        assert_eq!(
            boundary_of("Multipart/Form-Data;charset=utf-8; Boundary=\"a b\"").as_deref(),
            Some("a b")
        );
        assert_eq!(boundary_of("application/octet-stream"), None);
        assert_eq!(boundary_of("multipart/form-data"), None);
        assert_eq!(boundary_of("multipart/form-data; boundary="), None);
        assert_eq!(
            boundary_of("multipart/form-data; x; boundary=b").as_deref(),
            Some("b")
        );
    }

    #[test]
    fn file_parts() {
        let body: &[u8] = b"--XyZ\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\nhello\r\n--XyZ\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"a; b.mp3\"\r\nContent-Type: audio/mpeg\r\n\r\nID3\r\n\x00binary\r\n--XyZ--\r\n";
        let part = file_part(body, b"XyZ", b"audio").unwrap();
        assert_eq!(part.data, b"ID3\r\n\x00binary");
        assert_eq!(part.filename, b"a; b.mp3");
        assert_eq!(
            file_part(body, b"XyZ", b"missing").err(),
            Some(MultipartError::NoFilePart)
        );
        assert_eq!(
            file_part(&body[..body.len() - 12], b"XyZ", b"audio").err(),
            Some(MultipartError::Malformed)
        );
        assert_eq!(
            file_part(b"no boundary here", b"XyZ", b"audio").err(),
            Some(MultipartError::Malformed)
        );
        let preamble: &[u8] =
            b"junk\r\n--b\r\ncontent-disposition: form-data; name=audio\r\n\r\nx\r\n--b--";
        let part = file_part(preamble, b"b", b"audio").unwrap();
        assert_eq!((part.data, part.filename), (&b"x"[..], &b""[..]));
        assert_eq!(
            file_part(b"--b\r\nnone\r\n\r\nx\r\n--b--", b"b", b"audio").err(),
            Some(MultipartError::NoFilePart)
        );
        assert_eq!(
            file_part(b"--bX", b"b", b"audio").err(),
            Some(MultipartError::Malformed)
        );
        let long = vec![b'a'; 77];
        assert_eq!(
            file_part(b"", &long, b"audio").err(),
            Some(MultipartError::Malformed)
        );
    }

    #[test]
    fn disposition_params() {
        let d = b" form-data; name=\"audio\"; filename=\"x;y\" ; size = 3";
        assert_eq!(disposition_param(d, b"name"), Some(&b"audio"[..]));
        assert_eq!(disposition_param(d, b"FILENAME"), Some(&b"x;y"[..]));
        assert_eq!(disposition_param(d, b"size"), Some(&b"3"[..]));
        assert_eq!(disposition_param(d, b"other"), None);
        assert_eq!(disposition_param(b"form-data", b"name"), None);
        assert_eq!(disposition_param(b"form-data; name=\"open", b"name"), None);
    }

    #[test]
    fn pages_escape_and_paths() {
        let page = error_page(400, "</script><!-- x");
        let html = String::from_utf8(page.html).unwrap();
        assert!(!html.contains(PLACEHOLDER));
        assert!(html.contains("{\"error\":\"\\u003c/script>\\u003c!-- x\"}"));
        assert_eq!(page.status, 400);
        assert_eq!(RESULTS_HTML.matches(PLACEHOLDER).count(), 1);
        assert!(is_ui_path("/ui") && is_ui_path("/ui/"));
        assert!(!is_ui_path("/uix") && !is_ui_path("/api/ui"));
    }

    #[test]
    fn visible_matches_keep_valid_spans() {
        let v = json::parse(br#"[{"query_start":0,"query_stop":0.749},{"query_start":1,"query_stop":1.75},{"query_start":0,"query_stop":2},{"query_start":2,"query_stop":1},{},{"query_start":"bad","query_stop":4},3]"#).unwrap();
        let kept = visible_matches(&v);
        assert_eq!(kept.len(), 2);
        assert_eq!(
            kept[0].get("query_stop").and_then(Value::number),
            Some(1.75)
        );
        assert!(visible_matches(&Value::Null).is_empty());
    }

    #[test]
    fn base64_pads() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob\xff"), "Zm9vYv8=");
    }
}
