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

//! The HTTP client the load balancer and `olaf rest store|query|has` send
//! requests with (`std.http.Client.fetch`): one connection per request,
//! "connection: close", over TLS for `https://` (see `tls`). Errors are
//! named like Zig's.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};

use crate::rest::http::{head_end, parse_u64, trim};

/// A parsed `http://` or `https://` URL.
#[derive(Debug, PartialEq, Eq)]
pub struct Url<'a> {
    pub https: bool,
    /// As written, IPv6 with its brackets.
    pub host: &'a str,
    pub port: Option<u16>,
    /// Path and query ("" when there is none).
    pub target: &'a str,
}

fn is_scheme(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b[0].is_ascii_alphabetic()
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
}

fn port(text: &str) -> Result<u16, &'static str> {
    parse_u64(text.as_bytes())
        .and_then(|p| u16::try_from(p).ok())
        .ok_or("InvalidPort")
}

/// A parsed URI: the scheme, host, port and the rest.
pub type Uri<'a> = (&'a str, Option<&'a str>, Option<u16>, &'a str);

/// `std.Uri.parse`.
pub fn parse_uri(text: &str) -> Result<Uri<'_>, &'static str> {
    let (scheme, rest) = text.split_once(':').ok_or("InvalidFormat")?;
    if !is_scheme(scheme) {
        return Err("UnexpectedCharacter");
    }
    let Some(after) = rest.strip_prefix("//") else {
        return Ok((scheme, None, None, rest));
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let authority = &after[..end];
    let tail = &after[end..];
    if authority.is_empty() {
        if !tail.starts_with('/') {
            return Err("InvalidFormat");
        }
        return Ok((scheme, None, None, tail));
    }
    let start = authority.rfind('@').map_or(0, |i| i + 1);
    if start >= authority.len() {
        return Ok((scheme, None, None, tail));
    }
    let a = authority.as_bytes();
    if a[start] == b']' {
        return Err("InvalidFormat");
    }
    let mut host_end = authority.len();
    let mut p = None;
    if a[start] == b'[' {
        host_end = authority.rfind(']').ok_or("InvalidFormat")? + 1;
        if let Some(i) = authority.rfind(':') {
            if i >= host_end {
                p = Some(port(&authority[i + 1..])?);
            }
        }
    } else if let Some(i) = authority.rfind(':') {
        if i >= start {
            host_end = host_end.min(i);
            p = Some(port(&authority[i + 1..])?);
        }
    }
    if start >= host_end {
        return Err("InvalidFormat");
    }
    let host = &authority[start..host_end];
    if host.len() > 255 {
        return Err("InvalidHostName");
    }
    Ok((scheme, Some(host), p, tail))
}

/// The URL `fetch` connects to.
pub fn parse_url(text: &str) -> Result<Url<'_>, &'static str> {
    let (scheme, host, port, target) = parse_uri(text)?;
    let https = if scheme.eq_ignore_ascii_case("http") {
        false
    } else if scheme.eq_ignore_ascii_case("https") {
        true
    } else {
        return Err("UnsupportedUriScheme");
    };
    let host = host.filter(|h| !h.is_empty()).ok_or("UriMissingHost")?;
    let target = target.split('#').next().unwrap_or("");
    Ok(Url {
        https,
        host,
        port,
        target,
    })
}

/// The Zig name of a failed connect.
fn connect_error(e: &std::io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(libc::ECONNREFUSED) => "ConnectionRefused",
        Some(libc::ETIMEDOUT) => "Timeout",
        Some(libc::ENETUNREACH) => "NetworkUnreachable",
        Some(libc::EHOSTUNREACH) => "HostUnreachable",
        Some(libc::EADDRNOTAVAIL) => "AddressUnavailable",
        Some(libc::ECONNRESET) => "ConnectionResetByPeer",
        Some(libc::EACCES | libc::EPERM) => "AccessDenied",
        _ => "Unexpected",
    }
}

fn connect(host: &str, port: u16) -> Result<TcpStream, &'static str> {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let addresses = (bare, port)
        .to_socket_addrs()
        .map_err(|_| "UnknownHostName")?;
    let mut last = "UnknownHostName";
    for a in addresses {
        match TcpStream::connect(a) {
            Ok(s) => return Ok(s),
            Err(e) => last = connect_error(&e),
        }
    }
    Err(last)
}

/// A response: its status and body.
#[derive(Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Sends one request to `url` (POST with `payload`, else GET) and reads
/// the whole response.
pub fn fetch(url: &str, payload: Option<&[u8]>) -> Result<Response, &'static str> {
    let u = parse_url(url)?;
    if u.https {
        crate::rest::tls::prepare()?;
    }
    let stream = connect(u.host, u.port.unwrap_or(if u.https { 443 } else { 80 }))?;
    let target = if u.target.is_empty() { "/" } else { u.target };
    let host = match u.port {
        Some(p) => format!("{}:{p}", u.host),
        None => u.host.to_owned(),
    };
    let mut head = format!(
        "{} {target} HTTP/1.1\r\nhost: {host}\r\nuser-agent: olaf-rs\r\nconnection: close\r\n",
        if payload.is_some() { "POST" } else { "GET" }
    );
    if let Some(body) = payload {
        head.push_str("content-type: application/octet-stream\r\n");
        head.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(payload.unwrap_or_default());
    // A server may answer and close before the whole upload is sent (a
    // rejected request): its answer is still read.
    let (wrote, read, data) = if u.https {
        crate::rest::tls::exchange(&mut crate::rest::tls::connect(u.host, stream)?, &out)
    } else {
        exchange(stream, &out)
    };
    if data.is_empty() {
        return Err(if wrote.is_err() {
            "WriteFailed"
        } else if read.is_err() {
            "ReadFailed"
        } else {
            "HttpConnectionClosing"
        });
    }
    parse_response(&data)
}

fn exchange(
    mut stream: TcpStream,
    out: &[u8],
) -> (std::io::Result<()>, std::io::Result<usize>, Vec<u8>) {
    let wrote = stream.write_all(out).and_then(|()| stream.flush());
    let mut data = Vec::new();
    let read = stream.read_to_end(&mut data);
    (wrote, read, data)
}

/// The status and body of a whole response read to the end.
pub fn parse_response(data: &[u8]) -> Result<Response, &'static str> {
    let end = head_end(data).ok_or("HttpHeadersInvalid")?;
    let head = &data[..end];
    let rest = &data[end..];
    let mut lines = head
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let first = lines.next().unwrap_or_default();
    if first.len() < 12 || !(first.starts_with(b"HTTP/1.1 ") || first.starts_with(b"HTTP/1.0 ")) {
        return Err("HttpHeadersInvalid");
    }
    let status = std::str::from_utf8(&first[9..12])
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or("HttpHeadersInvalid")?;
    let mut length = None;
    let mut chunked = false;
    for line in lines {
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let name = &line[..colon];
        let value = trim(&line[colon + 1..], b" \t");
        if name.eq_ignore_ascii_case(b"content-length") {
            length = Some(parse_u64(value).ok_or("InvalidContentLength")?);
        } else if name.eq_ignore_ascii_case(b"transfer-encoding") {
            chunked = value.eq_ignore_ascii_case(b"chunked");
        }
    }
    let body = if chunked {
        dechunk(rest)?
    } else if let Some(len) = length {
        let len = usize::try_from(len).map_err(|_| "InvalidContentLength")?;
        rest.get(..len).ok_or("EndOfStream")?.to_vec()
    } else {
        rest.to_vec()
    };
    Ok(Response { status, body })
}

fn dechunk(mut rest: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut body = Vec::new();
    loop {
        let nl = rest.iter().position(|&b| b == b'\n').ok_or("EndOfStream")?;
        let line = rest[..nl].strip_suffix(b"\r").unwrap_or(&rest[..nl]);
        let size_text = trim(
            line.split(|&b| b == b';').next().unwrap_or_default(),
            b" \t",
        );
        let size = std::str::from_utf8(size_text)
            .ok()
            .and_then(|s| usize::from_str_radix(s, 16).ok())
            .ok_or("InvalidChunk")?;
        rest = &rest[nl + 1..];
        if size == 0 {
            return Ok(body);
        }
        body.extend_from_slice(rest.get(..size).ok_or("EndOfStream")?);
        rest = &rest[size..];
        rest = rest
            .strip_prefix(b"\r\n")
            .or_else(|| rest.strip_prefix(b"\n"))
            .ok_or("InvalidChunk")?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_parse_like_zig() {
        assert_eq!(
            parse_uri("http://127.0.0.1:8920/x?y"),
            Ok(("http", Some("127.0.0.1"), Some(8920), "/x?y"))
        );
        assert_eq!(
            parse_uri("http://[::1]:80"),
            Ok(("http", Some("[::1]"), Some(80), ""))
        );
        assert_eq!(parse_uri("http://u:p@h"), Ok(("http", Some("h"), None, "")));
        assert_eq!(
            parse_uri("http://h:+8_0"),
            Ok(("http", Some("h"), Some(80), ""))
        );
        assert_eq!(parse_uri("http://h:"), Err("InvalidPort"));
        assert_eq!(parse_uri("http://h:70000"), Err("InvalidPort"));
        assert_eq!(parse_uri("http://:80"), Err("InvalidFormat"));
        assert_eq!(parse_uri("http://]"), Err("InvalidFormat"));
        assert_eq!(parse_uri("http://[::1"), Err("InvalidFormat"));
        assert_eq!(parse_uri("http://u@"), Ok(("http", None, None, "")));
        assert_eq!(parse_uri("http://?"), Err("InvalidFormat"));
        assert_eq!(parse_uri("http:///p"), Ok(("http", None, None, "/p")));
        assert_eq!(parse_uri("1http://h"), Err("UnexpectedCharacter"));
        assert_eq!(parse_uri("nocolon"), Err("InvalidFormat"));
        assert_eq!(parse_uri("mailto:x"), Ok(("mailto", None, None, "x")));
        let long = format!("http://{}", "a".repeat(256));
        assert_eq!(parse_uri(&long), Err("InvalidHostName"));
    }

    #[test]
    fn urls_need_http_and_a_host() {
        assert_eq!(parse_url("ftp://h").unwrap_err(), "UnsupportedUriScheme");
        assert_eq!(parse_url("http:///x").unwrap_err(), "UriMissingHost");
        let u = parse_url("HTTPS://h/a#frag").unwrap();
        assert!(u.https);
        assert_eq!(u.target, "/a");
        assert_eq!(
            fetch("https://127.0.0.1:1/", None),
            Err("ConnectionRefused")
        );
    }

    #[test]
    fn responses_parse() {
        let r = parse_response(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhiXX").unwrap();
        assert_eq!(
            r,
            Response {
                status: 200,
                body: b"hi".to_vec()
            }
        );
        let r = parse_response(b"HTTP/1.0 404 Not Found\r\n\r\nall of it").unwrap();
        assert_eq!(r.body, b"all of it");
        let r = parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2;x\r\nab\r\n1\r\nc\r\n0\r\n\r\n").unwrap();
        assert_eq!(r.body, b"abc");
        assert!(parse_response(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nab").is_err());
        assert!(parse_response(b"garbage\r\n\r\n").is_err());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\n").is_err());
        assert!(
            parse_response(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nzz\r\n").is_err()
        );
    }

    #[test]
    fn fetch_talks_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 1024];
            while !got.ends_with(b"body") {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            s.write_all(b"HTTP/1.1 201 Created\r\ncontent-length: 2\r\n\r\nok")
                .unwrap();
            String::from_utf8(got).unwrap()
        });
        let r = fetch(
            &format!("http://127.0.0.1:{port}/api/store?identifier=x"),
            Some(b"body"),
        )
        .unwrap();
        assert_eq!(
            r,
            Response {
                status: 201,
                body: b"ok".to_vec()
            }
        );
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /api/store?identifier=x HTTP/1.1\r\nhost: 127.0.0.1:"));
        assert!(request.contains("content-length: 4\r\n"));
        drop(std::net::TcpListener::bind(("127.0.0.1", port)));
        assert_eq!(
            fetch(&format!("http://127.0.0.1:{port}/"), None),
            Err("ConnectionRefused")
        );
    }
}
