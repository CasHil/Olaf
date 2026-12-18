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

//! The REST API's local backend (`olaf_cli_rest_backend.zig`): answers
//! /api/store, /api/query, /api/stats and /api/healthz from this
//! instance's database, with the same session operations and JSON records
//! as `olaf store` / `olaf query --format json`.

use std::sync::{Condvar, Mutex, PoisonError};

use crate::audio::Stream;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::json::{self, Value};
use crate::output::{self, Format, QueryInfo, QueryStats, StoreSummary};
use crate::rest::api::{Answer, Backend, Endpoint, Request};
use crate::rest::envelope;
use crate::rest::ListenAddress;
use crate::session;
use crate::zfmt;

/// The endpoint name of this instance's own database in responses.
const ENDPOINT_NAME: &str = "local";

/// A counting semaphore (`Io.Semaphore`).
pub struct Semaphore {
    permits: Mutex<u32>,
    freed: Condvar,
}

impl Semaphore {
    pub fn new(permits: u32) -> Semaphore {
        Semaphore {
            permits: Mutex::new(permits),
            freed: Condvar::new(),
        }
    }

    /// Runs `f` holding one permit.
    pub fn with<T>(&self, f: impl FnOnce() -> T) -> T {
        {
            let mut n = self.permits.lock().unwrap_or_else(PoisonError::into_inner);
            while *n == 0 {
                n = self.freed.wait(n).unwrap_or_else(PoisonError::into_inner);
            }
            *n -= 1;
        }
        struct Release<'a>(&'a Semaphore);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                *self
                    .0
                    .permits
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) += 1;
                self.0.freed.notify_one();
            }
        }
        let _release = Release(self);
        f()
    }
}

pub struct LocalBackend<'a> {
    config: &'a Config,
    /// Bounds the store / query requests decoding and fingerprinting at once.
    workers: Semaphore,
}

impl<'a> LocalBackend<'a> {
    pub fn new(config: &'a Config) -> LocalBackend<'a> {
        LocalBackend {
            config,
            workers: Semaphore::new(config.rest_workers),
        }
    }

    fn answer(&self, req: &Request<'_>) -> Result<Answer> {
        let mut data = match req.endpoint {
            Endpoint::Health => Value::Object(vec![("status".into(), Value::String("ok".into()))]),
            Endpoint::Stats => self.stats()?,
            Endpoint::Store => self.workers.with(|| self.store(req))?,
            Endpoint::Query => self.workers.with(|| self.query(req))?,
        };
        // Every node supplies its actual profile, including when a query
        // produced no hits: the balancer can check empty shards too.
        let cfg = self.config;
        data.put(
            "extraction_profile",
            Value::String(session::extraction_profile(cfg)),
        );
        data.put("preset", Value::String(cfg.preset.clone()));
        let score = if cfg.spectral_backend == "gabor" {
            "alignment-v1"
        } else {
            "match-count-v1"
        };
        data.put("score_version", Value::String(score.into()));
        Ok(Answer {
            endpoint: ENDPOINT_NAME.into(),
            status: 200,
            data: Some(data),
            err: None,
        })
    }

    fn stats(&self) -> Result<Value> {
        let s = session::stats(self.config)?;
        let duration = f64::from(s.total_duration);
        let fingerprints = s.total_fingerprints as f64;
        let avg = if duration > 0.0 {
            fingerprints / duration
        } else {
            0.0
        };
        Ok(Value::Object(vec![
            ("song_count".into(), Value::Integer(i64::from(s.song_count))),
            ("total_duration_seconds".into(), envelope::fixed(duration)),
            (
                "total_fingerprints".into(),
                Value::Integer(s.total_fingerprints),
            ),
            ("avg_fingerprints_per_second".into(), envelope::fixed(avg)),
        ]))
    }

    /// Like `olaf store --with-ids <upload> <identifier>`: the JSON store
    /// (or skip) record.
    fn store(&self, req: &Request<'_>) -> Result<Value> {
        let cfg = self.config;
        let identifier = req.params.identifier.as_deref().unwrap_or_default();
        let internal_id = session::name_to_id(identifier);
        let mut record = Vec::new();
        let stored = session::stored_flags(cfg, &[identifier])?[0];
        if stored && cfg.skip_duplicates && !req.params.force {
            output::format_store_skip(
                &mut record,
                Format::Json,
                0,
                1,
                identifier.as_bytes(),
                internal_id,
            );
            return parse(&record);
        }
        let mut upload = Stream::memory(req.body, cfg.target_sample_rate)?;
        let (id, stats) = session::store(&mut upload, identifier, cfg)?;
        output::format_store_summary(
            &mut record,
            Format::Json,
            &StoreSummary {
                index: 0,
                total: 1,
                audio_identifier: identifier.as_bytes(),
                internal_id: id,
                fingerprints: stats.fingerprints,
                audio_seconds: stats.audio_seconds,
                cpu_seconds: stats.cpu_seconds,
            },
        );
        let mut data = parse(&record)?;
        // The record rounds audio_seconds to 0.1 s; `olaf rest store`
        // derives fp/s from this one, so it rounds like `olaf store`.
        data.put(
            "audio_seconds_exact",
            Value::NumberString(zfmt::fixed(stats.audio_seconds, 6)),
        );
        Ok(data)
    }

    /// Like `olaf query --format json [--fragmented]`: {"queries": [...]},
    /// one query object per fragment (one when not fragmented).
    fn query(&self, req: &Request<'_>) -> Result<Value> {
        let cfg = self.config;
        let label = req.params.identifier.as_deref().unwrap_or("upload");
        let exclude = if req.params.no_identity_match && req.params.identifier.is_some() {
            session::name_to_id(label)
        } else {
            0
        };
        let mut upload = Stream::memory(req.body, cfg.target_sample_rate)?;
        let mut out = b"{\"queries\":[".to_vec();
        // Exact durations: the query objects round them to 0.001 s, and
        // `olaf rest query` derives fingerprints_per_second from them.
        let mut durations = Vec::new();
        if req.params.fragmented {
            while let Some(fragment) = upload.next(cfg)? {
                if !durations.is_empty() {
                    out.push(b',');
                }
                durations.push(self.query_one(&mut out, &mut upload, label, exclude, fragment)?);
            }
        } else {
            durations.push(self.query_one(&mut out, &mut upload, label, exclude, 0.0)?);
        }
        out.extend_from_slice(b"]}");
        let mut data = parse(&out)?;
        if let Value::Object(entries) = &mut data {
            if let Some((_, Value::Array(queries))) =
                entries.iter_mut().find(|(k, _)| k == "queries")
            {
                for (q, d) in queries.iter_mut().zip(&durations) {
                    q.put(
                        "query_duration_seconds_exact",
                        Value::NumberString(zfmt::fixed(*d, 6)),
                    );
                }
            }
        }
        Ok(data)
    }

    /// Writes one query object; returns the exact audio duration queried.
    fn query_one(
        &self,
        out: &mut Vec<u8>,
        upload: &mut Stream,
        label: &str,
        exclude: u32,
        offset: f32,
    ) -> Result<f64> {
        let (matches, stats) = session::query_collect(upload, label, self.config, exclude)?;
        output::format_query_json(
            out,
            &QueryInfo {
                index: 0,
                total: 1,
                path: label.as_bytes(),
                offset,
            },
            &QueryStats {
                fingerprints: stats.fingerprints,
                audio_seconds: stats.audio_seconds,
                cpu_seconds: stats.cpu_seconds,
            },
            &matches,
        )?;
        Ok(stats.audio_seconds)
    }
}

fn parse(record: &[u8]) -> Result<Value> {
    json::parse_numbers_as_text(record)
}

impl Backend for LocalBackend<'_> {
    fn handle(&self, req: &Request<'_>) -> std::result::Result<Vec<Answer>, &'static str> {
        let answer = self.answer(req).unwrap_or_else(|e| match e {
            Error::ExtractionProfileMismatch => Answer::failure(
                ENDPOINT_NAME,
                409,
                "database extraction profile differs from this server",
            ),
            Error::AudioOpenFailed => Answer::failure(
                ENDPOINT_NAME,
                422,
                "could not decode the audio (ffmpeg failed)",
            ),
            Error::FileNotFound => Answer::failure(ENDPOINT_NAME, 500, "file not found"),
            e => Answer::failure(ENDPOINT_NAME, 500, e.name()),
        });
        Ok(vec![answer])
    }
}

/// The database folder of the instance listening on `address`:
/// db_folder/<host>_<port>/, dots and colons of the host as dashes.
pub fn addr_db_folder(db_folder: &str, address: &ListenAddress) -> String {
    let host = address.host.replace(['.', ':'], "-");
    let sep = if db_folder.is_empty() || db_folder.ends_with('/') {
        ""
    } else {
        "/"
    };
    format!("{db_folder}{sep}{host}_{}/", address.port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_folder_is_named_after_the_address() {
        let a = |host: &str, port| ListenAddress {
            host: host.into(),
            port,
        };
        assert_eq!(
            addr_db_folder("/tmp/mydb/", &a("127.0.0.1", 8920)),
            "/tmp/mydb/127-0-0-1_8920/"
        );
        assert_eq!(
            addr_db_folder("/tmp/mydb", &a("0.0.0.0", 1224)),
            "/tmp/mydb/0-0-0-0_1224/"
        );
        assert_eq!(
            addr_db_folder("/tmp/mydb/", &a("::1", 8920)),
            "/tmp/mydb/--1_8920/"
        );
        assert_eq!(addr_db_folder("", &a("::1", 1)), "--1_1/");
    }

    #[test]
    fn semaphore_bounds_concurrency() {
        let s = Semaphore::new(2);
        let busy = std::sync::atomic::AtomicU32::new(0);
        let most = std::sync::atomic::AtomicU32::new(0);
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    s.with(|| {
                        let now = busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        most.fetch_max(now, std::sync::atomic::Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        busy.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    });
                });
            }
        });
        assert_eq!(most.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(*s.permits.lock().unwrap(), 2);
    }
}
