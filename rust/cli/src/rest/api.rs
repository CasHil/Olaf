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
//! The types shared by the REST server, the response envelope and the load
//! balancer (upstream's `olaf_rest_api.zig`): the endpoints, a parsed
//! request, one endpoint's result and the `Backend` that answers requests (a
//! local database, or the load balancer, which forwards to other servers).

use crate::json::Value;
use crate::rest::params::Params;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    Store,
    Query,
    Stats,
    Health,
}

impl Endpoint {
    const ALL: [Endpoint; 4] = [
        Endpoint::Store,
        Endpoint::Query,
        Endpoint::Stats,
        Endpoint::Health,
    ];

    /// The path below /api/ ("healthz"; "healtz" is accepted too).
    pub fn path(self) -> &'static str {
        match self {
            Endpoint::Store => "store",
            Endpoint::Query => "query",
            Endpoint::Stats => "stats",
            Endpoint::Health => "healthz",
        }
    }

    /// store and query take audio as the POST body; stats and health are GETs.
    pub fn takes_audio(self) -> bool {
        matches!(self, Endpoint::Store | Endpoint::Query)
    }

    /// The endpoint for a request path, or `None`. Trailing slashes are ignored.
    pub fn route(target_path: &str) -> Option<Endpoint> {
        let name = target_path.trim_end_matches('/').strip_prefix("/api/")?;
        if name == "healtz" {
            return Some(Endpoint::Health);
        }
        Endpoint::ALL.into_iter().find(|e| e.path() == name)
    }
}

/// A request to a backend.
#[derive(Clone, Debug)]
pub struct Request<'a> {
    pub endpoint: Endpoint,
    pub params: Params,
    /// The query string (without '?'), forwarded unchanged by the load balancer.
    pub raw_query: &'a str,
    /// The uploaded audio (store / query); empty otherwise.
    pub body: &'a [u8],
}

/// What one endpoint (one database) answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// "local" for the instance's own database, else the backend URL.
    pub endpoint: String,
    /// HTTP status of this endpoint's answer.
    pub status: u16,
    /// The endpoint's answer; `None` when it failed.
    pub data: Option<Value>,
    /// Why it failed; `None` on success.
    pub err: Option<String>,
}

impl Answer {
    pub fn ok(&self) -> bool {
        self.err.is_none()
    }

    pub fn failure(endpoint: &str, status: u16, message: &str) -> Answer {
        Answer {
            endpoint: endpoint.to_owned(),
            status,
            data: None,
            err: Some(message.to_owned()),
        }
    }
}

/// Answers requests with one result per endpoint that served them. Called
/// concurrently from connection threads. An `Err` is the name of the error
/// the request failed with (Zig's `@errorName`).
pub trait Backend: Sync {
    fn handle(&self, req: &Request<'_>) -> Result<Vec<Answer>, &'static str>;
}

#[cfg(test)]
mod tests {
    use super::Endpoint;

    #[test]
    fn route() {
        assert_eq!(Endpoint::route("/api/store"), Some(Endpoint::Store));
        assert_eq!(Endpoint::route("/api/query/"), Some(Endpoint::Query));
        assert_eq!(Endpoint::route("/api/healthz"), Some(Endpoint::Health));
        assert_eq!(Endpoint::route("/api/healtz"), Some(Endpoint::Health));
        assert_eq!(Endpoint::route("/api/stats"), Some(Endpoint::Stats));
        assert_eq!(Endpoint::route("/api/delete"), None);
        assert_eq!(Endpoint::route("/store"), None);
    }
}
