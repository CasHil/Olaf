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

//! The HTTP server (`olaf_rest_server.zig`): one thread per connection
//! (keep-alive), routes /api/<endpoint>, checks parameters and the body,
//! and answers every request with a response envelope. What an endpoint
//! does is up to the `Backend`.

use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::json::Value;
use crate::log;
use crate::rest::api::{Answer, Backend, Endpoint, Request};
use crate::rest::envelope;
use crate::rest::http::{BodyError, Conn, Method, Request as HttpRequest};
use crate::rest::params;
use crate::rest::ListenAddress;
use crate::zfmt;

/// The log scope of every line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Rest,
    RestLb,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Scope::Rest => "olaf_rest",
            Scope::RestLb => "olaf_rest_lb",
        }
    }

    pub fn info(self, args: std::fmt::Arguments<'_>) {
        log::scoped("info", self.name(), args);
    }

    pub fn warn(self, args: std::fmt::Arguments<'_>) {
        log::scoped("warning", self.name(), args);
    }

    pub fn err(self, args: std::fmt::Arguments<'_>) {
        log::scoped("error", self.name(), args);
    }
}

/// Answers the requests it recognizes (the web page): `Some(keep_alive)`,
/// or `None` to leave the request to the API.
pub trait Extension: Sync {
    fn handle(
        &self,
        conn: &mut Conn<TcpStream>,
        req: &mut HttpRequest,
    ) -> std::result::Result<Option<bool>, &'static str>;
}

pub struct Options<'a> {
    pub host: String,
    pub port: u16,
    /// Largest accepted audio upload.
    pub max_body_bytes: usize,
    /// Shown at startup ("olaf rest serve", "olaf rest serve-lb").
    pub name: &'static str,
    /// Query summaries keep at most this many matches per query.
    pub max_matches: Option<usize>,
    /// Starts every request log line ("[127.0.0.1:8921] ") when one process
    /// serves several instances; empty for one.
    pub log_label: String,
    pub scope: Scope,
    /// Offered every request first.
    pub extension: Option<Box<dyn Extension + 'a>>,
}

/// The URL a client on this machine reaches a server listening on
/// `address` at: a wildcard address is reached on loopback.
pub fn client_url(address: &ListenAddress) -> String {
    let is_v6 = address.host.contains(':');
    let host = if address.host == "0.0.0.0" {
        "127.0.0.1"
    } else if is_v6 && address.host == "::" {
        "::1"
    } else {
        &address.host
    };
    if is_v6 {
        format!("http://[{host}]:{}", address.port)
    } else {
        format!("http://{host}:{}", address.port)
    }
}

/// Listen on `opts.host:opts.port`, with a clear message when that fails.
/// Rust's listener sets SO_REUSEADDR (not SO_REUSEPORT), like upstream's
/// `listenExclusive`: a port another server listens on stays refused.
pub fn bind(opts: &Options<'_>) -> Result<TcpListener> {
    let Ok(ip) = opts.host.parse::<IpAddr>() else {
        opts.scope.err(format_args!(
            "'{}' is not an IP address to listen on (e.g. 127.0.0.1 or 0.0.0.0)",
            opts.host
        ));
        return Err(Error::InvalidConfigValue);
    };
    let listener = TcpListener::bind(SocketAddr::new(ip, opts.port)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            opts.scope.err(format_args!(
                "port {} on {} is already in use (is another olaf rest serve running?)",
                opts.port, opts.host
            ));
        } else {
            opts.scope.err(format_args!(
                "cannot listen on {}:{}: {}",
                opts.host,
                opts.port,
                listen_error(&e)
            ));
        }
        Error::ListenFailed
    })?;
    opts.scope.info(format_args!(
        "{}{} listening on http://{}:{}",
        opts.log_label, opts.name, opts.host, opts.port
    ));
    Ok(listener)
}

/// The Zig error a failed listen reports.
fn listen_error(e: &std::io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(libc::EACCES) => "error.AccessDenied",
        Some(libc::EADDRNOTAVAIL) => "error.AddressUnavailable",
        _ => "error.ListenFailed",
    }
}

/// Serve `backends[i]` with `opts[i]` until the process is stopped. Every
/// address is bound first: a busy port fails before any instance serves.
pub fn serve_all(backends: &[&dyn Backend], opts: &[Options<'_>]) -> Result<()> {
    let listeners = opts.iter().map(bind).collect::<Result<Vec<_>>>()?;
    std::thread::scope(|s| {
        for ((backend, o), listener) in backends.iter().zip(opts).zip(&listeners) {
            s.spawn(move || run(*backend, o, listener));
        }
    });
    Ok(())
}

/// Accept connections until the process stops.
fn run(backend: &dyn Backend, opts: &Options<'_>, listener: &TcpListener) {
    std::thread::scope(|s| loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionAborted => continue,
            Err(e) => {
                // e.g. out of file descriptors: back off instead of spinning.
                opts.scope
                    .warn(format_args!("accept failed: {}", Error::from(&e)));
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        let spawned = std::thread::Builder::new().spawn_scoped(s, move || {
            connection(backend, opts, stream);
        });
        if let Err(e) = spawned {
            opts.scope
                .warn(format_args!("accept failed: {}", Error::from(&e)));
        }
    });
}

fn connection(backend: &dyn Backend, opts: &Options<'_>, stream: TcpStream) {
    let mut conn = Conn::new(stream);
    loop {
        let Some(mut req) = conn.receive_head() else {
            return; // closed, or not HTTP
        };
        match handle(backend, opts, &mut conn, &mut req) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                opts.scope.warn(format_args!("request failed: error.{e}"));
                return;
            }
        }
    }
}

type Handled = std::result::Result<bool, &'static str>;

/// Answer one request; returns whether the connection can be reused.
fn handle(
    backend: &dyn Backend,
    opts: &Options<'_>,
    conn: &mut Conn<TcpStream>,
    req: &mut HttpRequest,
) -> Handled {
    if let Some(ext) = &opts.extension {
        if let Some(keep) = ext.handle(conn, req)? {
            return Ok(keep);
        }
    }
    let start = Instant::now();
    let method = req.head.method;
    let target = req.head.target.clone();
    let (path, raw_query) = match target.find('?') {
        Some(i) => (&target[..i], &target[i + 1..]),
        None => (target.as_str(), ""),
    };
    let Some(endpoint) = Endpoint::route(path) else {
        return reject(
            conn,
            req,
            opts,
            404,
            "unknown path; use /api/store, /api/query, /api/stats or /api/healthz",
        );
    };
    let wanted = if endpoint.takes_audio() {
        Method::Post
    } else {
        Method::Get
    };
    if method != wanted && !(wanted == Method::Get && method == Method::Head) {
        let message = format!("/api/{} expects {}", endpoint.path(), wanted.name());
        return reject(conn, req, opts, 405, &message);
    }
    let p = match params::parse(endpoint, raw_query) {
        Ok(p) => p,
        Err(message) => return reject(conn, req, opts, 400, &message),
    };

    let mut body = Vec::new();
    if endpoint.takes_audio() {
        let too_large = format!(
            "audio larger than rest_max_body_mb ({} bytes)",
            opts.max_body_bytes
        );
        if req
            .head
            .content_length
            .is_some_and(|len| len > opts.max_body_bytes as u64)
        {
            return reject(conn, req, opts, 413, &too_large);
        }
        if conn.write_expect_continue(req).is_err() {
            return Ok(false);
        }
        body = match conn.read_body(req, opts.max_body_bytes) {
            Ok(b) => b,
            // Chunked upload over the limit: the rest is not read.
            Err(BodyError::TooLong) => {
                return respond(conn, req, opts, 413, false, Content::Message(&too_large));
            }
            Err(BodyError::Failed) => return Ok(false),
        };
        if body.is_empty() {
            return respond(
                conn,
                req,
                opts,
                400,
                true,
                Content::Message("empty body: send the audio file as the request body"),
            );
        }
    }

    let request = Request {
        endpoint,
        params: p,
        raw_query,
        body: &body,
    };
    let results = backend
        .handle(&request)
        .unwrap_or_else(|e| vec![Answer::failure("local", 500, e)]);
    let status = envelope::status(&results).min(999);
    let keep = respond(
        conn,
        req,
        opts,
        status,
        true,
        Content::Results(endpoint, &results),
    )?;

    let ms = start.elapsed().as_millis();
    let summary = envelope::summary(endpoint, &results, opts.max_matches);
    let line = format_request_log(&RequestLog {
        label: &opts.log_label,
        method: method.name(),
        path,
        identifier: request.params.identifier.as_deref(),
        body_bytes: body.len(),
        status,
        ms,
        endpoint,
        results: &results,
        summary: &summary,
    });
    opts.scope.info(format_args!("{line}"));
    for r in &results {
        if let Some(e) = &r.err {
            opts.scope.warn(format_args!(
                "{}{}: {} {e}",
                opts.log_label, r.endpoint, r.status
            ));
        }
    }
    Ok(keep)
}

/// What one answered request is logged with.
pub struct RequestLog<'a> {
    pub label: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub identifier: Option<&'a str>,
    pub body_bytes: usize,
    pub status: u16,
    pub ms: u128,
    pub endpoint: Endpoint,
    pub results: &'a [Answer],
    /// The response's summary (`envelope::summary`).
    pub summary: &'a Value,
}

fn string_field<'a>(v: &'a Value, name: &str) -> Option<&'a str> {
    v.get(name).and_then(Value::as_str)
}

/// `@intFromFloat` of a JSON number, saturated like the release build.
fn whole(v: Option<&Value>) -> u64 {
    v.and_then(Value::number).map_or(0, |n| n as u64)
}

/// One line per request: what was asked and what the endpoints answered.
pub fn format_request_log(e: &RequestLog<'_>) -> String {
    let mut w = format!("{}{} {}", e.label, e.method, e.path);
    if let Some(id) = e.identifier {
        let _ = write!(w, " identifier={id}");
    }
    if e.body_bytes >= 1024 * 1024 {
        let mb = e.body_bytes as f64 / (1024.0 * 1024.0);
        let _ = write!(w, " {} MB", zfmt::fixed(mb, 1));
    } else if e.body_bytes > 0 {
        let _ = write!(w, " {} KB", e.body_bytes.div_ceil(1024));
    }
    let _ = write!(w, " -> {} in {} ms", e.status, e.ms);

    let n_ok = e.results.iter().filter(|r| r.ok()).count();
    if n_ok == 0 {
        w.push_str(": failed");
        return w;
    }
    w.push_str(": ");
    // Counts only when there is more than one endpoint, or a failure.
    let counts = e.results.len() > 1 || n_ok < e.results.len();
    if counts {
        let _ = write!(w, "{n_ok}/{} endpoints ok", e.results.len());
    }
    let s = e.summary;
    match e.endpoint {
        Endpoint::Store => {
            if counts {
                w.push_str(", ");
            }
            let action = string_field(s, "action").unwrap_or("stored");
            let what = if action == "skip" {
                "skipped (already stored)"
            } else {
                "stored"
            };
            let _ = write!(
                w,
                "{what} on {}",
                string_field(s, "endpoint").unwrap_or("?")
            );
            if let Some(id) = s.get("internal_id").and_then(Value::number) {
                let _ = write!(w, " (internal_id {})", id as u64);
            }
        }
        Endpoint::Query => {
            if counts {
                w.push_str(", ");
            }
            let matches = match s.get("matches") {
                Some(Value::Array(items)) => items.as_slice(),
                _ => &[],
            };
            let n = matches.len();
            let _ = write!(w, "{n} match{}", if n == 1 { "" } else { "es" });
            if let Some(best) = matches.first() {
                let _ = write!(
                    w,
                    ", best {} (match_count {})",
                    string_field(best, "path").unwrap_or("?"),
                    whole(best.get("match_count"))
                );
                if e.results.len() > 1 {
                    let _ = write!(w, " on {}", string_field(best, "endpoint").unwrap_or("?"));
                }
            }
        }
        Endpoint::Stats => {
            if counts {
                w.push_str(", ");
            }
            let _ = write!(w, "{} songs", whole(s.get("song_count")));
        }
        Endpoint::Health => {
            if !counts {
                w.push_str(string_field(s, "status").unwrap_or("ok"));
            }
        }
    }
    w
}

enum Content<'a> {
    Message(&'a str),
    Results(Endpoint, &'a [Answer]),
}

const JSON_HEADERS: [(&str, &str); 1] = [("content-type", "application/json")];

fn respond(
    conn: &mut Conn<TcpStream>,
    req: &mut HttpRequest,
    opts: &Options<'_>,
    status: u16,
    keep_alive: bool,
    content: Content<'_>,
) -> Handled {
    let mut out = Vec::new();
    match content {
        Content::Message(m) => envelope::write_error(&mut out, m),
        Content::Results(endpoint, results) => {
            envelope::write(&mut out, endpoint, results, opts.max_matches);
        }
    }
    conn.respond(req, status, keep_alive, &JSON_HEADERS, &out)?;
    Ok(keep_alive && req.head.keep_alive)
}

/// Refuse a request before reading its body. A client waiting for
/// "100 Continue" gets the answer instead (and the connection is closed);
/// an announced body up to the size limit is drained first so the client
/// does not see a reset mid-upload; any other body closes the connection.
fn reject(
    conn: &mut Conn<TcpStream>,
    req: &mut HttpRequest,
    opts: &Options<'_>,
    status: u16,
    message: &str,
) -> Handled {
    opts.scope.info(format_args!(
        "{}{} {} -> {status}: {message}",
        opts.log_label,
        req.head.method.name(),
        req.head.target
    ));
    let mut keep_alive = true;
    if req.head.expect.is_some() {
        req.head.expect = None;
        keep_alive = false;
    } else if req.head.method.request_has_body() {
        let len = req.head.content_length.unwrap_or(u64::MAX); // chunked: unknown
        keep_alive = len <= opts.max_body_bytes as u64;
        if keep_alive && !conn.discard_body(req) {
            return Ok(false);
        }
    }
    respond(
        conn,
        req,
        opts,
        status,
        keep_alive,
        Content::Message(message),
    )
}
