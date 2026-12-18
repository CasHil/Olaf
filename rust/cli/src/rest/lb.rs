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

//! The load balancer backend (`olaf rest serve-lb`, `olaf_rest_lb.zig`):
//! the same API, answered by other `olaf rest serve` (or serve-lb)
//! instances. A store goes to one backend (random, or chosen by a hash of
//! the identifier); query, stats and health go to all of them concurrently.
//! Their results are concatenated, "local" renamed to the backend's URL.

use std::sync::{Mutex, PoisonError};

use crate::json::Value;
use crate::rest::api::{Answer, Backend, Endpoint, Request};
use crate::rest::envelope;
use crate::rest::fetch;
use crate::rest::params::Params;
use crate::rest::server::Scope;

/// How `store` picks its backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreStrategy {
    /// Any backend, uniformly at random.
    Random,
    /// Always the same backend for the same identifier.
    Hash,
}

impl StoreStrategy {
    pub fn parse(name: &str) -> Option<StoreStrategy> {
        match name {
            "random" => Some(StoreStrategy::Random),
            "hash" => Some(StoreStrategy::Hash),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            StoreStrategy::Random => "random",
            StoreStrategy::Hash => "hash",
        }
    }
}

pub struct LbBackend {
    /// Base URLs ("http://host:port"), without a trailing slash.
    backends: Vec<String>,
    strategy: StoreStrategy,
    prng: Mutex<u64>,
}

/// splitmix64: the random store strategy only needs a uniform pick.
fn next_random(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn random_seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.finish()
}

/// What one backend answered.
struct Forwarded {
    results: Vec<Answer>,
    /// The backend could not be reached (connection refused, reset, ...).
    unreachable_backend: bool,
    summary: Option<Value>,
}

fn one(r: Answer) -> Vec<Answer> {
    vec![r]
}

fn health_request() -> Request<'static> {
    Request {
        endpoint: Endpoint::Health,
        params: Params::default(),
        raw_query: "",
        body: &[],
    }
}

impl LbBackend {
    pub fn new(backends: Vec<String>, strategy: StoreStrategy) -> LbBackend {
        LbBackend {
            backends,
            strategy,
            prng: Mutex::new(random_seed()),
        }
    }

    fn store_start(&self, identifier: &str) -> usize {
        let n = self.backends.len() as u64;
        let pick = match self.strategy {
            StoreStrategy::Hash => wyhash(0, identifier.as_bytes()) % n,
            StoreStrategy::Random => {
                let mut state = self.prng.lock().unwrap_or_else(PoisonError::into_inner);
                // Lemire's multiply-shift (unbiased enough for picking a node).
                ((u128::from(next_random(&mut state)) * u128::from(n)) >> 64) as u64
            }
        };
        usize::try_from(pick).unwrap_or(0)
    }

    /// Store on one backend; when it cannot be reached, the next one.
    fn store(&self, req: &Request<'_>) -> Vec<Answer> {
        // Check the whole pool before routing a write: failover when nodes
        // are down, but never mix profiles knowingly.
        if self.backends.len() > 1 {
            let health = self.fan_out(&health_request());
            if health.iter().any(|r| r.status == 409) {
                return health;
            }
        }
        let start = self.store_start(req.params.identifier.as_deref().unwrap_or(""));
        let mut last = Vec::new();
        for k in 0..self.backends.len() {
            let base = &self.backends[(start + k) % self.backends.len()];
            let f = forward(base, req);
            if !f.unreachable_backend {
                return f.results;
            }
            Scope::RestLb.warn(format_args!(
                "store: {base} unreachable, trying the next backend"
            ));
            last = f.results;
        }
        last
    }

    /// Ask every backend at once and concatenate their results.
    fn fan_out(&self, req: &Request<'_>) -> Vec<Answer> {
        let all: Vec<Answer> = std::thread::scope(|s| {
            let tasks: Vec<_> = self
                .backends
                .iter()
                .map(|base| s.spawn(move || forward(base, req).results))
                .collect();
            tasks
                .into_iter()
                .flat_map(|t| t.join().unwrap_or_default())
                .collect()
        });
        if !compatible(&all) {
            return one(Answer::failure(
                "serve-lb",
                409,
                "incompatible extraction profiles or score versions",
            ));
        }
        all
    }
}

impl Backend for LbBackend {
    fn handle(&self, req: &Request<'_>) -> Result<Vec<Answer>, &'static str> {
        if self.backends.is_empty() {
            return Ok(one(Answer::failure(
                "serve-lb",
                503,
                "no backends configured (rest_lb_backends)",
            )));
        }
        Ok(if req.endpoint == Endpoint::Store {
            self.store(req)
        } else {
            self.fan_out(req)
        })
    }
}

/// A legacy-only pool remains usable; a mixed pool cannot establish
/// comparable scores. A conflict propagates even from a nested balancer.
fn compatible(results: &[Answer]) -> bool {
    let mut profile: Option<&str> = None;
    let mut version: Option<&str> = None;
    let mut legacy = false;
    for r in results {
        if r.status == 409 {
            return false;
        }
        if !r.ok() {
            continue;
        }
        let Some(data @ Value::Object(_)) = &r.data else {
            return false;
        };
        let (p, v) = (data.get("extraction_profile"), data.get("score_version"));
        if p.is_none() && v.is_none() {
            legacy = true;
            continue;
        }
        let (Some(Value::String(p)), Some(Value::String(v))) = (p, v) else {
            return false;
        };
        if let (Some(id), Some(ver)) = (profile, version) {
            if id != p || ver != v {
                return false;
            }
        }
        profile = Some(p);
        version = Some(v);
    }
    !legacy || profile.is_none()
}

/// Ask every backend's /api/healthz at once: per backend `None` when it
/// answered healthy, else why not.
pub fn probe(backends: &[String]) -> Vec<Option<String>> {
    std::thread::scope(|s| {
        let tasks: Vec<_> = backends
            .iter()
            .map(|base| {
                s.spawn(move || {
                    forward(base, &health_request())
                        .results
                        .into_iter()
                        .find_map(|r| r.err)
                })
            })
            .collect();
        tasks
            .into_iter()
            .map(|t| t.join().unwrap_or(Some("out of memory".into())))
            .collect()
    })
}

/// Send `req` to the instance at `base` and return its results and summary
/// (`olaf rest store|query|has`).
pub fn send(base: &str, req: &Request<'_>) -> (Vec<Answer>, Option<Value>) {
    let f = forward(base, req);
    (f.results, f.summary)
}

/// Send `req` to `base` and read back its envelope's results. Failures
/// (unreachable, not an olaf rest response, a rejected request) are a
/// failed result.
fn forward(base: &str, req: &Request<'_>) -> Forwarded {
    let url = format!(
        "{base}/api/{}{}{}",
        req.endpoint.path(),
        if req.raw_query.is_empty() { "" } else { "?" },
        req.raw_query
    );
    let payload = req.endpoint.takes_audio().then_some(req.body);
    let res = match fetch::fetch(&url, payload) {
        Ok(r) => r,
        Err(e) => {
            return Forwarded {
                results: one(Answer::failure(
                    base,
                    502,
                    &format!("backend unreachable: {e}"),
                )),
                unreachable_backend: true,
                summary: None,
            };
        }
    };
    let failed = |message: &str| Forwarded {
        results: one(Answer::failure(
            base,
            if res.status < 400 { 502 } else { res.status },
            message,
        )),
        unreachable_backend: false,
        summary: None,
    };
    let Some(parsed) = envelope::parse(&res.body) else {
        return failed("not an olaf rest serve response");
    };
    if parsed.results.is_empty() {
        return failed(parsed.message.as_deref().unwrap_or("no results"));
    }
    let mut results = parsed.results;
    for r in &mut results {
        if r.endpoint == "local" {
            base.clone_into(&mut r.endpoint);
        }
    }
    Forwarded {
        results,
        unreachable_backend: false,
        summary: parsed.summary,
    }
}

/// A backend URL as configured, checked and without trailing slashes.
pub fn normalize_url(url: &str) -> Option<&str> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return None;
    }
    let trimmed = url.trim_end_matches('/');
    fetch::parse_uri(trimmed).ok()?;
    Some(trimmed)
}

const SECRET: [u64; 4] = [
    0xa076_1d64_78bd_642f,
    0xe703_7ed1_a0b4_28db,
    0x8ebc_6af0_9c88_c6e3,
    0x5899_65cc_7537_4cc3,
];

fn mum(a: u64, b: u64) -> (u64, u64) {
    let x = u128::from(a) * u128::from(b);
    (x as u64, (x >> 64) as u64)
}

fn mix(a: u64, b: u64) -> u64 {
    let (a, b) = mum(a, b);
    a ^ b
}

fn read(bytes: usize, data: &[u8]) -> u64 {
    let mut buf = [0u8; 8];
    buf[..bytes].copy_from_slice(&data[..bytes]);
    u64::from_le_bytes(buf)
}

/// `std.hash.Wyhash.hash(seed, input)`.
pub fn wyhash(seed: u64, input: &[u8]) -> u64 {
    let mut state = [seed ^ mix(seed ^ SECRET[0], SECRET[1]); 3];
    let (a, b);
    let len = input.len();
    if len <= 16 {
        if len >= 4 {
            let end = len - 4;
            let quarter = (len >> 3) << 2;
            a = (read(4, input) << 32) | read(4, &input[quarter..]);
            b = (read(4, &input[end..]) << 32) | read(4, &input[end - quarter..]);
        } else if len > 0 {
            a = (u64::from(input[0]) << 16)
                | (u64::from(input[len >> 1]) << 8)
                | u64::from(input[len - 1]);
            b = 0;
        } else {
            a = 0;
            b = 0;
        }
    } else {
        let mut i = 0;
        if len >= 48 {
            while i + 48 < len {
                for (j, s) in state.iter_mut().enumerate() {
                    let x = read(8, &input[i + 16 * j..]);
                    let y = read(8, &input[i + 16 * j + 8..]);
                    *s = mix(x ^ SECRET[j + 1], y ^ *s);
                }
                i += 48;
            }
            state[0] ^= state[1] ^ state[2];
        }
        let rest = &input[i..];
        let mut k = 0;
        while k + 16 < rest.len() {
            state[0] = mix(
                read(8, &rest[k..]) ^ SECRET[1],
                read(8, &rest[k + 8..]) ^ state[0],
            );
            k += 16;
        }
        a = read(8, &input[len - 16..]);
        b = read(8, &input[len - 8..]);
    }
    let (a, b) = mum(a ^ SECRET[1], b ^ state[0]);
    mix(a ^ SECRET[0] ^ len as u64, b ^ SECRET[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wyhash_matches_zig() {
        let vectors: [(u64, u64, &str); 7] = [
            (0, 0x0409_638e_e2bd_e459, ""),
            (1, 0xa841_2d09_1b5f_e0a9, "a"),
            (2, 0x32dd_92e4_b291_5153, "abc"),
            (3, 0x8619_1240_89a3_a16b, "message digest"),
            (4, 0x7a43_afb6_1d7f_5f40, "abcdefghijklmnopqrstuvwxyz"),
            (
                5,
                0xff42_329b_90e5_0d58,
                "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
            ),
            (
                6,
                0xc39c_ab13_b115_aad3,
                "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
            ),
        ];
        for (seed, expected, input) in vectors {
            assert_eq!(wyhash(seed, input.as_bytes()), expected, "{input}");
        }
    }

    #[test]
    fn urls_normalize() {
        assert_eq!(
            normalize_url("http://127.0.0.1:8920/"),
            Some("http://127.0.0.1:8920")
        );
        assert_eq!(
            normalize_url("https://olaf.example.org/node1"),
            Some("https://olaf.example.org/node1")
        );
        assert_eq!(normalize_url("127.0.0.1:8920"), None);
        assert_eq!(normalize_url("http://h:x"), None);
    }

    #[test]
    fn hash_strategy_keeps_an_identifier_on_one_backend() {
        let mut lb = LbBackend::new(
            vec!["http://a".into(), "http://b".into(), "http://c".into()],
            StoreStrategy::Hash,
        );
        let first = lb.store_start("song-42");
        assert_eq!(first, (wyhash(0, b"song-42") % 3) as usize);
        for _ in 0..10 {
            assert_eq!(lb.store_start("song-42"), first);
        }
        lb.strategy = StoreStrategy::Random;
        let mut seen = [false; 3];
        for _ in 0..200 {
            seen[lb.store_start("x")] = true;
        }
        assert_eq!(seen, [true; 3]);
    }

    #[test]
    fn profiles_and_scorers_must_agree() {
        let node = |text: &str| Answer {
            endpoint: "node".into(),
            status: 200,
            data: Some(crate::json::parse_numbers_as_text(text.as_bytes()).unwrap()),
            err: None,
        };
        let p = node(r#"{"extraction_profile":"p","score_version":"1","queries":[]}"#);
        let q = node(r#"{"extraction_profile":"q","score_version":"1"}"#);
        let v2 = node(r#"{"extraction_profile":"p","score_version":"2"}"#);
        let legacy = node(r#"{"queries":[]}"#);
        let half = node(r#"{"extraction_profile":"p"}"#);
        let offline = Answer::failure("offline", 502, "unreachable");
        assert!(compatible(&[p.clone(), p.clone(), offline.clone()]));
        assert!(compatible(&[legacy.clone(), legacy.clone()]));
        for other in [&q, &v2, &legacy, &half] {
            assert!(!compatible(&[p.clone(), other.clone()]));
        }
        assert!(!compatible(&[
            p.clone(),
            Answer::failure("nested", 409, "x")
        ]));
        let no_data = Answer {
            data: None,
            ..p.clone()
        };
        assert!(!compatible(&[no_data]));
        assert!(compatible(&[]));
    }

    #[test]
    fn no_backends_is_503() {
        let lb = LbBackend::new(Vec::new(), StoreStrategy::Random);
        let r = lb.handle(&health_request()).unwrap();
        assert_eq!(r[0].status, 503);
        assert_eq!(StoreStrategy::parse("hash"), Some(StoreStrategy::Hash));
        assert_eq!(StoreStrategy::parse("x"), None);
        assert_eq!(StoreStrategy::Random.name(), "random");
    }
}
