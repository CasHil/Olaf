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

//! Running work over many files (`olaf_cli_threading.zig`): a bounded
//! parallel executor, the per-file store, query and delete jobs, the
//! transcoding jobs and the scratch file paths.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::audio::Stream;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::log;
use crate::output::{self, Format, QueryFormat, QueryInfo};
use crate::session::{self, DeleteResult};
use crate::util::AudioFile;

static TEMP_ROOT: OnceLock<String> = OnceLock::new();
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Sets where scratch files go (from `TMPDIR`, `TEMP` or `TMP`).
pub fn set_temp_root(dir: &str) {
    let _ = TEMP_ROOT.set(dir.to_owned());
}

/// The scratch directory; the old name, so `clear` also removes leftovers.
pub fn temp_audio_dir() -> String {
    crate::util::join(
        TEMP_ROOT.get().map_or("/tmp", String::as_str),
        "olaf_raw_audio_cache",
    )
}

fn thread_id() -> u64 {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: gettid has no arguments and cannot fail.
        (unsafe { libc::syscall(libc::SYS_gettid) }) as u64
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
}

/// A fresh base path for a worker's scratch files.
pub fn create_temp_path(suffix: &str) -> Result<String> {
    let dir = temp_audio_dir();
    std::fs::create_dir_all(&dir)?;
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    Ok(format!("{dir}/olaf_audio_{}_{seq}{suffix}", thread_id()))
}

/// Runs `worker(item, index, total)` over every item, on up to `threads`
/// threads. Every item is attempted; a failure is logged as
/// `Failed to process <label>: <error>`. Returns the number of failures.
pub fn for_each_parallel<T: Sync>(
    items: &[T],
    threads: u32,
    label: impl Fn(&T) -> &str + Sync,
    worker: impl Fn(&T, usize, usize) -> Result<()> + Sync,
) -> usize {
    let threads = (threads as usize).min(items.len());
    let failures = AtomicUsize::new(0);
    let run = |i: usize| {
        if let Err(e) = worker(&items[i], i, items.len()) {
            failures.fetch_add(1, Ordering::Relaxed);
            log::err(format_args!("Failed to process {}: {e}", label(&items[i])));
        }
    };
    if threads <= 1 {
        (0..items.len()).for_each(run);
        return failures.into_inner();
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                run(i);
            });
        }
    });
    failures.into_inner()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Query,
    Store,
    Delete,
}

/// One per-file job.
pub struct AudioJob<'a> {
    pub config: &'a Config,
    pub action: Action,
    pub output_format: QueryFormat,
    pub store_format: Format,
    /// Drop matches against the query's own identifier (dedup).
    pub filter_identity: bool,
    /// Query in fragments instead of the whole file.
    pub fragmented: bool,
    /// Store only: already indexed files get a skip record.
    pub skip: Option<&'a [bool]>,
}

fn audio_worker(job: &AudioJob<'_>, file: &AudioFile, index: usize, total: usize) -> Result<()> {
    let exclude = if job.filter_identity {
        session::name_to_id(&file.identifier)
    } else {
        0
    };
    if job.skip.is_some_and(|s| s[index]) {
        output::write_store_skip(
            job.store_format,
            index,
            total,
            file.identifier.as_bytes(),
            session::name_to_id(&file.identifier),
        );
        return Ok(());
    }
    if job.fragmented {
        let mut stream = Stream::open(file, job.config)?;
        while let Some(start) = stream.next(job.config)? {
            let info = QueryInfo {
                index,
                total,
                path: file.path.as_bytes(),
                offset: start,
            };
            session::query(
                &info,
                &mut stream,
                &file.identifier,
                job.config,
                exclude,
                job.output_format,
                false,
            )?;
        }
        return Ok(());
    }
    if job.action == Action::Delete {
        let status = match session::delete_status(&file.identifier, job.config)? {
            DeleteResult::Deleted(_) => {
                let mut stream = Stream::open(file, job.config)?;
                session::delete(&mut stream, &file.identifier, job.config)?
            }
            other => other,
        };
        let id = file.identifier.as_bytes();
        match status {
            DeleteResult::Deleted(n) => output::write_delete_record(index, total, id, Some(n), ""),
            DeleteResult::NotIndexed => {
                output::write_delete_record(index, total, id, None, "not indexed")
            }
            DeleteResult::NoDatabase => {
                output::write_delete_record(index, total, id, None, "no database yet")
            }
        }
        return Ok(());
    }
    let mut stream = Stream::open(file, job.config)?;
    match job.action {
        Action::Query => {
            let info = QueryInfo {
                index,
                total,
                path: file.path.as_bytes(),
                offset: 0.0,
            };
            session::query(
                &info,
                &mut stream,
                &file.identifier,
                job.config,
                exclude,
                job.output_format,
                file.raw_pipe,
            )
        }
        Action::Store => {
            let (internal_id, stats) = session::store(&mut stream, &file.identifier, job.config)?;
            output::write_store_summary(
                job.store_format,
                &output::StoreSummary {
                    index,
                    total,
                    audio_identifier: file.identifier.as_bytes(),
                    internal_id,
                    fingerprints: stats.fingerprints,
                    audio_seconds: stats.audio_seconds,
                    cpu_seconds: stats.cpu_seconds,
                },
            );
            Ok(())
        }
        Action::Delete => Ok(()),
    }
}

/// Runs `job` over every file after checking (and for store and query,
/// creating) the database; any failure ends in `ProcessingFailed`.
pub fn run_audio_job(files: &[AudioFile], threads: u32, job: &AudioJob<'_>) -> Result<()> {
    session::prepare_db(job.config, job.action != Action::Delete)?;
    let failures = for_each_parallel(
        files,
        threads,
        |f| f.path.as_str(),
        |f, i, n| audio_worker(job, f, i, n),
    );
    if failures > 0 {
        return Err(Error::ProcessingFailed);
    }
    Ok(())
}

/// One `to_raw` / `to_wav` conversion.
pub struct TranscodeJob {
    pub input: String,
    pub input_abs: String,
    pub output: String,
    pub col1: String,
    pub col2: String,
}

/// Converts every job, rejecting outputs that would overwrite their input
/// or an output claimed earlier in the run. Returns the failure count.
pub fn run_transcode_jobs(
    jobs: Vec<TranscodeJob>,
    threads: u32,
    rate: u32,
    wav: bool,
    force: bool,
) -> usize {
    let mut failures = 0;
    let mut runnable = Vec::new();
    let mut claimed: Vec<(String, String)> = Vec::new();
    for job in jobs {
        if job.output == job.input_abs {
            log::err(format_args!(
                "{}: output would overwrite the input, skipping",
                job.input
            ));
            failures += 1;
            continue;
        }
        if let Some((_, by)) = claimed.iter().find(|(o, _)| *o == job.output) {
            log::err(format_args!(
                "{}: output {} is already produced by {by} in this run, skipping",
                job.input, job.output
            ));
            failures += 1;
            continue;
        }
        claimed.push((job.output.clone(), job.input.clone()));
        runnable.push(job);
    }
    let lock = Mutex::new(());
    failures
        + for_each_parallel(
            &runnable,
            threads,
            |j| j.input.as_str(),
            |job, index, total| {
                let exists = std::fs::metadata(&job.output).is_ok();
                let skip = exists && !force;
                if !skip {
                    let part = format!("{}.part", job.output);
                    let converted = crate::audio::convert(&job.input, &part, rate, wav)
                        .and_then(|()| std::fs::rename(&part, &job.output).map_err(Error::from));
                    if let Err(e) = converted {
                        let _ = std::fs::remove_file(&part);
                        return Err(e);
                    }
                }
                let _guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let note = if skip {
                    ",SKIPPED: output exists (use -f to re-convert)"
                } else {
                    ""
                };
                crate::zprint!("{}/{},{},{}{note}\n", index + 1, total, job.col1, job.col2);
                Ok(())
            },
        )
}
