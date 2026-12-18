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
//! Request parameters (upstream's `olaf_rest_params.zig`): the URL query
//! string, named like the CLI options (`identifier` is the audio identifier
//! of `olaf store --with-ids`).

use crate::rest::api::Endpoint;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Params {
    /// store: the audio identifier (required). query: the label reported as
    /// query_path, and the identity excluded by no_identity_match.
    pub identifier: Option<String>,
    /// store: re-store an identifier that is already indexed (`olaf store -f`).
    pub force: bool,
    /// query: drop matches against `identifier` (`--no-identity-match`).
    pub no_identity_match: bool,
    /// query: match fragments of fragment_duration_in_seconds (`--fragmented`).
    pub fragmented: bool,
}

/// Which parameters each endpoint accepts; anything else is an error, like
/// an unknown CLI option.
fn allowed(endpoint: Endpoint, name: &[u8]) -> bool {
    let names: &[&[u8]] = match endpoint {
        Endpoint::Store => &[b"identifier", b"force"],
        Endpoint::Query => &[b"identifier", b"no_identity_match", b"fragmented"],
        Endpoint::Stats | Endpoint::Health => &[],
    };
    names.contains(&name)
}

/// Parses `query` ("a=1&b=x"); `Err` explains what is wrong.
pub fn parse(endpoint: Endpoint, query: &str) -> Result<Params, String> {
    let mut p = Params::default();
    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let (name, value) = match pair.find('=') {
            Some(i) => (&pair[..i], &pair[i + 1..]),
            None => (pair, ""),
        };
        let name = decode(name.as_bytes());
        let value = decode(value.as_bytes());
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        if !allowed(endpoint, &name) {
            return Err(format!(
                "unknown parameter '{}' for /api/{}",
                text(&name),
                endpoint.path()
            ));
        }
        if name == b"identifier" {
            p.identifier = Some(text(&value));
            continue;
        }
        let Some(flag) = parse_bool(&value) else {
            return Err(format!(
                "parameter '{}' expects true or false, got '{}'",
                text(&name),
                text(&value)
            ));
        };
        match name.as_slice() {
            b"force" => p.force = flag,
            b"no_identity_match" => p.no_identity_match = flag,
            _ => p.fragmented = flag,
        }
    }
    if endpoint == Endpoint::Store && p.identifier.as_deref().is_none_or(str::is_empty) {
        return Err("/api/store needs an 'identifier' parameter".into());
    }
    Ok(p)
}

/// The query string for `p` (without '?'): the inverse of `parse`. Only set
/// values are written, and only the endpoint's own parameters.
pub fn encode_query(endpoint: Endpoint, p: &Params) -> String {
    let mut out = String::new();
    if let Some(id) = &p.identifier {
        if allowed(endpoint, b"identifier") {
            out.push_str("identifier=");
            encode(&mut out, id.as_bytes());
        }
    }
    for (name, set) in [
        ("force", p.force),
        ("no_identity_match", p.no_identity_match),
        ("fragmented", p.fragmented),
    ] {
        if set && allowed(endpoint, name.as_bytes()) {
            if !out.is_empty() {
                out.push('&');
            }
            out.push_str(name);
            out.push_str("=true");
        }
    }
    out
}

/// A flag given without a value (`?force`) is true.
fn parse_bool(v: &[u8]) -> Option<bool> {
    let is = |words: &[&[u8]]| words.iter().any(|w| v.eq_ignore_ascii_case(w));
    if is(&[b"", b"1", b"true", b"yes"]) {
        Some(true)
    } else if is(&[b"0", b"false", b"no"]) {
        Some(false)
    } else {
        None
    }
}

/// Percent-decoding, with '+' as a space (form encoding). A malformed
/// escape, or one that ends the text, is kept literally.
pub fn decode(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match s[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < s.len() => match (hex(s[i + 1]), hex(s[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(u8::try_from(h * 16 + l).unwrap_or(0));
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    out
}

/// Percent-encodes `s` for a query string value.
pub fn encode(out: &mut String, s: &[u8]) {
    for &ch in s {
        if ch.is_ascii_alphanumeric() || b"-._~".contains(&ch) {
            out.push(ch as char);
        } else {
            out.push_str(&format!("%{ch:02X}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_upstream() {
        let p = parse(Endpoint::Store, "identifier=a%20b+c&force").unwrap();
        assert_eq!(p.identifier.as_deref(), Some("a b c"));
        assert!(p.force);
        assert_eq!(
            parse(Endpoint::Store, "force=1"),
            Err("/api/store needs an 'identifier' parameter".into())
        );
        assert_eq!(
            parse(Endpoint::Query, "force=1"),
            Err("unknown parameter 'force' for /api/query".into())
        );
        assert_eq!(
            parse(Endpoint::Query, "fragmented=maybe"),
            Err("parameter 'fragmented' expects true or false, got 'maybe'".into())
        );
        let q = parse(Endpoint::Query, "&&no_identity_match=YES&fragmented=0").unwrap();
        assert!(q.no_identity_match && !q.fragmented);
        // A malformed escape, or one cut short, stays as it is.
        assert_eq!(decode(b"%zz%4"), b"%zz%4");
        assert_eq!(decode(b"x%41"), b"xA");
        assert_eq!(decode(b"%41x"), b"Ax");
    }

    #[test]
    fn encodes_the_endpoint_parameters() {
        let p = Params {
            identifier: Some("a b/é".into()),
            force: true,
            no_identity_match: true,
            fragmented: true,
        };
        assert_eq!(
            encode_query(Endpoint::Store, &p),
            "identifier=a%20b%2F%C3%A9&force=true"
        );
        assert_eq!(
            encode_query(Endpoint::Query, &p),
            "identifier=a%20b%2F%C3%A9&no_identity_match=true&fragmented=true"
        );
        assert_eq!(encode_query(Endpoint::Stats, &p), "");
    }
}
