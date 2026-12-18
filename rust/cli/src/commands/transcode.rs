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

//! `olaf to_wav` and `olaf to_raw`.

use super::Args;
use crate::error::{Error, Result};
use crate::log;
use crate::threading::{run_transcode_jobs, TranscodeJob};
use crate::util;
use crate::zprint;

fn run(args: &Args<'_>, wav: bool) -> Result<()> {
    let mut failures = 0;
    let mut jobs = Vec::new();
    for file in &args.audio_files {
        let input_abs = match std::fs::canonicalize(&file.path) {
            Ok(_) => util::realpath(&file.path).unwrap_or_default(),
            Err(e) => {
                log::err(format_args!("{}: {}", file.path, Error::from(e)));
                failures += 1;
                continue;
            }
        };
        let stem = util::stem(&input_abs).to_owned();
        let (output, col1, col2) = if wav {
            let without_ext = util::join(util::dirname(&input_abs).unwrap_or("."), &stem);
            let output = format!("{without_ext}.wav");
            (output.clone(), without_ext, output)
        } else {
            let output = format!("olaf_audio_{stem}.raw");
            (output.clone(), file.path.clone(), output)
        };
        jobs.push(TranscodeJob {
            input: file.path.clone(),
            input_abs,
            output,
            col1,
            col2,
        });
    }
    failures += run_transcode_jobs(
        jobs,
        args.threads,
        args.config.target_sample_rate,
        wav,
        args.force,
    );
    if failures > 0 {
        zprint!(
            "{} conversion completed with {failures} error(s)\n",
            if wav { "WAV" } else { "RAW" }
        );
        return Err(Error::ProcessingFailed);
    }
    Ok(())
}

pub fn to_wav(args: &mut Args<'_>) -> Result<()> {
    run(args, true)
}

pub fn to_raw(args: &mut Args<'_>) -> Result<()> {
    run(args, false)
}
