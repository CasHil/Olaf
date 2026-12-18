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

//! The per-file commands: store, query, has, delete, dedup and print, plus
//! config.

use super::Args;
use crate::error::{Error, Result};
use crate::has;
use crate::output::{self, Format, QueryFormat};
use crate::session;
use crate::threading::{run_audio_job, Action, AudioJob};
use crate::zprint;

pub fn config(args: &mut Args<'_>) -> Result<()> {
    zprint!("Current Olaf Configuration:\n");
    output::emit_stdout(args.config.settings_text().as_bytes());
    Ok(())
}

pub fn store(args: &mut Args<'_>) -> Result<()> {
    if args.audio_files.is_empty() {
        zprint!("No audio files provided to store.\n");
        return Ok(());
    }
    if args.store_format() == Format::Csv {
        output::emit_stderr(output::STORE_CSV_HEADER.as_bytes());
    }
    store_files(args)
}

/// Stores the files, skipping the ones already indexed when
/// `skip_duplicates` is set and `--force` is not given (also dedup's store
/// step).
fn store_files(args: &Args<'_>) -> Result<()> {
    let config = args.config;
    let stored = if config.skip_duplicates && !args.force {
        let identifiers: Vec<&str> = args
            .audio_files
            .iter()
            .map(|f| f.identifier.as_str())
            .collect();
        Some(session::stored_flags(config, &identifiers)?)
    } else {
        None
    };
    run_audio_job(
        &args.audio_files,
        args.threads,
        &AudioJob {
            config,
            action: Action::Store,
            output_format: QueryFormat::Csv,
            store_format: args.store_format(),
            filter_identity: false,
            fragmented: false,
            skip: stored.as_deref(),
        },
    )
}

fn run_query(args: &Args<'_>, allow_identity_match: bool) -> Result<()> {
    run_audio_job(
        &args.audio_files,
        args.threads,
        &AudioJob {
            config: args.config,
            action: Action::Query,
            output_format: args.query_format(),
            store_format: if args.fragmented {
                Format::Human
            } else {
                args.store_format()
            },
            filter_identity: !allow_identity_match,
            fragmented: args.fragmented,
            skip: None,
        },
    )
}

pub fn query(args: &mut Args<'_>) -> Result<()> {
    if args.format == Some(Format::Human) {
        zprint!("query output has no human format; use --format csv or json.\n");
        return Err(Error::Usage);
    }
    if args.audio_files.is_empty() {
        zprint!("No audio files provided to query.\n");
        return Ok(());
    }
    run_query(args, args.allow_identity_match)
}

pub fn dedup(args: &mut Args<'_>) -> Result<()> {
    if args.audio_files.is_empty() {
        zprint!("No audio files provided to dedup.\n");
        return Ok(());
    }
    if !args.skip_store {
        if args.store_format() == Format::Csv {
            output::emit_stderr(output::STORE_CSV_HEADER.as_bytes());
        }
        store_files(args)?;
    }
    // dedup means "find duplicates": self-matches are always filtered.
    run_query(args, false)
}

/// `has` prints json (default) or text, never csv.
pub fn has_format(args: &Args<'_>) -> Result<Format> {
    let f = args.format.unwrap_or(Format::Json);
    if f == Format::Csv {
        zprint!("'has' prints json or text; use --format json or --format text.\n");
        return Err(Error::Usage);
    }
    Ok(f)
}

pub fn has(args: &mut Args<'_>) -> Result<()> {
    let format = has_format(args)?;
    let threshold = args.threshold.unwrap_or(args.config.has_min_match_count);
    has::run_local(
        &args.audio_files,
        args.threads,
        args.config,
        threshold,
        format,
    )
}

pub fn delete(args: &mut Args<'_>) -> Result<()> {
    if args.audio_files.is_empty() {
        zprint!("No audio files provided to delete.\n");
        return Ok(());
    }
    // Deletes serialize on the LMDB writer anyway: one at a time.
    run_audio_job(
        &args.audio_files,
        1,
        &AudioJob {
            config: args.config,
            action: Action::Delete,
            output_format: QueryFormat::Csv,
            store_format: Format::Human,
            filter_identity: false,
            fragmented: false,
            skip: None,
        },
    )
}

pub fn print(args: &mut Args<'_>) -> Result<()> {
    if args.audio_files.len() != 1 {
        crate::log::err(format_args!("olaf print expects exactly one audio file"));
        return Err(Error::Usage);
    }
    crate::print::run(args.config, &args.audio_files[0], args.verbose)
}

/// `olaf rest` without a subcommand (the dispatcher handles that first).
pub fn rest_group(_args: &mut Args<'_>) -> Result<()> {
    zprint!("olaf rest <serve|serve-lb|store|query|has> ...\n");
    Err(Error::Usage)
}
