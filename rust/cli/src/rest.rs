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

//! The REST commands (`olaf rest ...`). Listen addresses are parsed here;
//! the servers and clients follow in their own change.

use crate::commands::Args;
use crate::error::{Error, Result};
use crate::log;

/// A `--listen` / `rest_listen` address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListenAddress {
    pub host: String,
    pub port: u16,
}

fn parse_port(text: &str) -> Option<u16> {
    if !text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|&p| p != 0)
}

/// `host:port`, `[v6]:port` or a port alone (on 127.0.0.1).
pub fn parse_listen(text: &str) -> Option<ListenAddress> {
    let Some(colon) = text.rfind(':') else {
        return Some(ListenAddress {
            host: "127.0.0.1".into(),
            port: parse_port(text)?,
        });
    };
    let mut host = &text[..colon];
    if host.len() >= 2 && host.starts_with('[') && host.ends_with(']') {
        host = &host[1..host.len() - 1];
    }
    let port = parse_port(&text[colon + 1..])?;
    host.parse::<std::net::IpAddr>().ok()?;
    Some(ListenAddress {
        host: host.to_owned(),
        port,
    })
}

fn pending(name: &str) -> Result<()> {
    log::err(format_args!(
        "'olaf rest {name}' is not part of this build yet"
    ));
    Err(Error::ProcessingFailed)
}

pub fn serve(_args: &mut Args<'_>) -> Result<()> {
    pending("serve")
}

pub fn serve_lb(_args: &mut Args<'_>) -> Result<()> {
    pending("serve-lb")
}

pub fn store(_args: &mut Args<'_>) -> Result<()> {
    pending("store")
}

pub fn query(_args: &mut Args<'_>) -> Result<()> {
    pending("query")
}

pub fn has(_args: &mut Args<'_>) -> Result<()> {
    pending("has")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_addresses() {
        assert_eq!(
            parse_listen("8920"),
            Some(ListenAddress {
                host: "127.0.0.1".into(),
                port: 8920
            })
        );
        assert_eq!(
            parse_listen("0.0.0.0:80"),
            Some(ListenAddress {
                host: "0.0.0.0".into(),
                port: 80
            })
        );
        assert_eq!(
            parse_listen("[::1]:80"),
            Some(ListenAddress {
                host: "::1".into(),
                port: 80
            })
        );
        assert_eq!(parse_listen("0"), None);
        assert_eq!(parse_listen("+80"), None);
        assert_eq!(parse_listen("localhost:80"), None);
        assert_eq!(parse_listen(""), None);
    }
}
