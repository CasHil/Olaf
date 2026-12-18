//! Runs extraction and one of the store, query, delete or print actions on a
//! recording (`olaf_runner.c`, `olaf_stream_processor.c`).

use crate::cfmt::fx;
use crate::config::Config;
use crate::db::{identifier_id, Db, Metadata};
use crate::features::{Features, Status};
use crate::matcher::Matcher;
use crate::reader::Reader;
use crate::spectral::Spectral;
use crate::writers::{self, DbWriter};

/// What the runner does with the fingerprints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Query,
    Store,
    Delete,
    Print,
}

/// Shared state for a sequence of recordings: settings, mode and index.
pub struct Runner {
    pub config: Config,
    pub mode: Mode,
    pub db: Option<Db>,
}

impl Runner {
    /// Opens the index (read-only for queries, none for printing). Returns
    /// `None` for invalid settings.
    pub fn new(mode: Mode, config: Config) -> Option<Runner> {
        if !config.check() {
            return None;
        }
        let db = match mode {
            Mode::Print => None,
            _ => Some(Db::new(&config.db_folder, mode == Mode::Query)),
        };
        Some(Runner { config, mode, db })
    }

    /// Commits and closes the index.
    pub fn destroy(self) {
        if let Some(db) = self.db {
            db.destroy();
        }
    }

    /// Discards uncommitted changes and closes the index.
    pub fn abort(self) {
        if let Some(db) = self.db {
            db.abort();
        }
    }
}

/// Summary of one processed recording.
#[derive(Clone, Copy, Debug, Default)]
pub struct Summary {
    pub audio_duration: f64,
    pub cpu_time: f64,
    pub fingerprints: usize,
}

fn cpu_clock() -> f64 {
    // Process CPU time, as C's clock() measures it.
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) };
    ts.tv_sec as f64 + (ts.tv_nsec / 1000) as f64 / 1e6
}

/// Processes one recording read from `raw_path` (standard input for `None`)
/// and identified by `orig_path`. Returns `None` when the audio cannot be
/// opened (the OS error is in `errno`), `Some(Err(()))` when reading failed.
pub fn process(
    runner: &mut Runner,
    raw_path: Option<&str>,
    orig_path: &[u8],
) -> Result<Result<Summary, ()>, std::io::Error> {
    let config = runner.config.clone();
    let mode = runner.mode;
    let hop = config.audio_step_size as usize;
    let id = identifier_id(orig_path);
    let mut features = Features::new(&config, mode == Mode::Query);
    let mut frontend = Spectral::new(hop, config.sqrt_magnitude)
        .ok_or_else(|| std::io::Error::from_raw_os_error(libc::ENOMEM))?;
    let mut matcher = (mode == Mode::Query).then(|| Matcher::new(&config));
    let mut reader = Reader::new(hop, raw_path)?;
    let mut samples = vec![0f32; config.audio_block_size as usize];
    let mut audio_eof = false;
    let is_stdin = orig_path == b"stdin";

    let mut db_writer = matches!(mode, Mode::Store | Mode::Delete).then(|| DbWriter::new(id));
    if mode == Mode::Print {
        writers::write_header();
    }

    let start = cpu_clock();
    let status = loop {
        let status = features.next();
        if status == Status::NeedInput {
            let totals = features.totals();
            if totals.frames != 0 && totals.frames.is_multiple_of(100) && is_stdin {
                let seconds = reader.total_samples_read() as f64 / config.audio_sample_rate as f64;
                eprintln!("Time: {}s  fps: {} ", fx(seconds, 3), totals.fingerprints);
            }
            // Read until the front end yields a frame or the input ends.
            loop {
                if let Some(power) = frontend.next() {
                    features.push(power);
                    break;
                }
                if audio_eof {
                    features.close();
                    break;
                }
                let n = reader.read_samples(&mut samples[..hop]);
                audio_eof = n < hop;
                if reader.failed() || !frontend.feed(&samples[..n]) {
                    features.fail();
                    break;
                }
                if audio_eof {
                    frontend.flush();
                }
            }
            continue;
        }
        if status != Status::Ready {
            break status;
        }
        let fingerprints = features.fingerprints();
        if fingerprints.is_empty() {
            continue;
        }
        let db = runner.db.as_mut();
        match mode {
            Mode::Query => {
                if let (Some(m), Some(db)) = (matcher.as_mut(), db) {
                    m.match_fingerprints(db, fingerprints);
                }
            }
            Mode::Store | Mode::Delete => {
                if let (Some(w), Some(db)) = (db_writer.as_mut(), db) {
                    w.append(db, fingerprints, mode == Mode::Store);
                }
            }
            Mode::Print => writers::write_fingerprints(fingerprints),
        }
    };
    if status == Status::Error {
        drop(reader);
        return Ok(Err(()));
    }
    let totals = *features.totals();
    if totals.peak_overflows != 0 || totals.fingerprint_overflows != 0 {
        eprintln!(
            "FFT capacity reached: {} dropped peaks, {} fingerprint overflows",
            totals.peak_overflows, totals.fingerprint_overflows
        );
    }
    let audio_duration = reader.total_samples_read() as f64 / config.audio_sample_rate as f64;
    let meta = || Metadata::new(audio_duration as f32, totals.fingerprints as i64, orig_path);

    match mode {
        Mode::Query => {
            if let (Some(m), Some(db)) = (matcher.as_mut(), runner.db.as_mut()) {
                m.print_results(db);
            }
        }
        Mode::Store => {
            let db = runner.db.as_mut().expect("store mode opens the index"); // INFALLIBLE: Runner::new
            if let Some(w) = db_writer.take() {
                w.finish(db, true);
            }
            db.store_meta_data(id, &meta());
        }
        Mode::Delete => {
            let db = runner.db.as_mut().expect("delete mode opens the index"); // INFALLIBLE: Runner::new
            if let Some(w) = db_writer.take() {
                w.finish(db, false);
            }
            db.delete_meta_data(id);
        }
        Mode::Print => {}
    }

    let cpu_time = cpu_clock() - start;
    let ratio = audio_duration / cpu_time;
    let verb = match mode {
        Mode::Store => "Stored",
        Mode::Query => "Matched",
        Mode::Delete => "Deleted",
        Mode::Print => "Printed",
    };
    let per_second = totals.fingerprints as f64 / audio_duration;
    eprintln!(
        "{} {} fp's from {}s ({} fp/s) in {}s ({} times realtime)",
        verb,
        totals.fingerprints,
        fx(audio_duration, 1),
        fx(per_second, 0),
        fx(cpu_time, 3),
        fx(ratio, 0)
    );
    drop(reader);
    Ok(Ok(Summary {
        audio_duration,
        cpu_time,
        fingerprints: totals.fingerprints,
    }))
}
