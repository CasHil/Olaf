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

//! The commands (`olaf_cli_commands/`): their help, the options each one
//! accepts, and what they do.

mod cache;
mod clear;
pub mod files;
mod stats;
mod transcode;

use crate::config::Config;
use crate::error::Result;
use crate::help::Opt;
use crate::output::{Format, QueryFormat};
use crate::util::AudioFile;

/// Command-line options; each command lists the ones it accepts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flag {
    Threads,
    NoIdentityMatch,
    WithIds,
    Fragmented,
    SkipStore,
    Format,
    Force,
    Verbose,
    Listen,
    Instances,
    Threshold,
    Files,
    Db,
    Limit,
}

/// Parsed arguments, shared by all commands.
pub struct Args<'a> {
    pub audio_files: Vec<AudioFile>,
    pub threads: u32,
    pub fragmented: bool,
    pub use_audio_ids: bool,
    pub allow_identity_match: bool,
    pub skip_store: bool,
    pub force: bool,
    pub verbose: bool,
    pub files: bool,
    pub db: bool,
    pub limit: Option<u64>,
    pub listen: Option<String>,
    pub instances: u16,
    pub endpoint: Option<String>,
    pub threshold: Option<u32>,
    pub format: Option<Format>,
    pub config: &'a Config,
    #[expect(
        dead_code,
        reason = "used by the REST server and browser UI (PARITY.md phase 7)"
    )]
    pub home: Option<&'a str>,
}

impl<'a> Args<'a> {
    pub fn new(config: &'a Config, home: Option<&'a str>) -> Args<'a> {
        Args {
            audio_files: Vec::new(),
            threads: 1,
            fragmented: false,
            use_audio_ids: false,
            allow_identity_match: true,
            skip_store: false,
            force: false,
            verbose: false,
            files: false,
            db: false,
            limit: None,
            listen: None,
            instances: 1,
            endpoint: None,
            threshold: None,
            format: None,
            config,
            home,
        }
    }

    pub fn store_format(&self) -> Format {
        self.format.unwrap_or(Format::Human)
    }

    pub fn query_format(&self) -> QueryFormat {
        if self.format.unwrap_or(Format::Csv) == Format::Json {
            QueryFormat::Json
        } else {
            QueryFormat::Csv
        }
    }
}

pub type Execute = fn(&mut Args<'_>) -> Result<()>;

/// A command and its help.
pub struct Command {
    pub name: &'static str,
    pub description: &'static str,
    /// The usage synopsis after "olaf <name> ".
    pub help: &'static str,
    pub options: &'static [Opt],
    pub needs_audio_files: bool,
    pub flags: &'static [Flag],
    /// An http(s):// argument is the endpoint URL.
    pub accepts_endpoint: bool,
    pub subcommands: &'static [Command],
    pub execute: Execute,
}

const fn opt(name: &'static str, text: &'static str) -> Opt {
    Opt { name, text }
}

const FORCE_CONVERT: Opt = opt(
    "-f, --force",
    "Convert again when the output file already exists.",
);
const THREADS: Opt = opt("--threads n", "The number of threads to use.");
const FRAGMENTED: Opt = opt("--fragmented", "Chop queries into fragments of fragment_duration_in_seconds (default 30s, 5s overlap) and match each fragment.");
const URL: Opt = opt("url", "The endpoint, e.g. http://127.0.0.1:8920 (default: the olaf rest serve on config rest_listen).");
const SENT: Opt = opt("--threads n", "The number of files sent at the same time.");
const NO_IDENTITY: Opt = opt("--no-identity-match", "Identity matches are not reported.");

const fn command(
    name: &'static str,
    description: &'static str,
    help: &'static str,
    options: &'static [Opt],
    needs_audio_files: bool,
    flags: &'static [Flag],
    execute: Execute,
) -> Command {
    Command {
        name,
        description,
        help,
        options,
        needs_audio_files,
        flags,
        accepts_endpoint: false,
        subcommands: &[],
        execute,
    }
}

const fn client(mut c: Command) -> Command {
    c.accepts_endpoint = true;
    c
}

use Flag as F;

static REST_SUBCOMMANDS: [Command; 5] = [
    command(
        "rest serve",
        "Serve the REST API for this database on rest_listen (default 127.0.0.1:8920): POST /api/store?identifier=id, POST /api/query, GET /api/stats, GET /api/healthz.\nThe database is db_folder/<host>_<port>/ (rest_append_db_path_with_addr).",
        "[--listen host:port|port] [-n count]",
        &[
            opt("--listen host:port|port", "Listen there instead of rest_listen (a port alone: 127.0.0.1)."),
            opt("-n count", "Serve count instances, on consecutive ports, each with its own database (backends for serve-lb)."),
        ],
        false,
        &[F::Listen, F::Instances],
        crate::rest::serve,
    ),
    command(
        "rest serve-lb",
        "Serve the REST API on rest_lb_listen (default 127.0.0.1:9920), answered by the `olaf rest serve` instances in rest_lb_backends: a store goes to one of them (rest_lb_store_strategy); query, stats and health go to all, with the results of every instance in one response.",
        "[--listen host:port|port]",
        &[opt("--listen host:port|port", "Listen there instead of rest_lb_listen (a port alone: 127.0.0.1).")],
        false,
        &[F::Listen],
        crate::rest::serve_lb,
    ),
    client(command(
        "rest store",
        "Store audio through an olaf rest serve (or serve-lb) endpoint, printing what 'olaf store' prints.",
        "[url] [--threads n] [-f] [--format <human|csv|json>] [audio_file...] | --with-ids [[audio_file audio_identifier]...]",
        &[
            URL,
            SENT,
            opt("-f, --force", "Re-store audio that is already indexed."),
            opt("--format <human|csv|json>", "Store record format (default: human)."),
        ],
        true,
        &[F::Threads, F::WithIds, F::Format, F::Force],
        crate::rest::store,
    )),
    client(command(
        "rest query",
        "Query through an olaf rest serve (or serve-lb) endpoint, printing what 'olaf query' prints.",
        "[url] [--fragmented] [--threads n] [--format <csv|json>] [audio_file...] | --with-ids [[audio_file audio_identifier]...]",
        &[
            URL,
            opt("--fragmented", "Match fragments of the endpoint's fragment_duration_in_seconds."),
            SENT,
            NO_IDENTITY,
            opt("--format <csv|json>", "Output format (default: csv)."),
        ],
        true,
        &[F::Threads, F::Fragmented, F::NoIdentityMatch, F::Format, F::WithIds],
        crate::rest::query,
    )),
    client(command(
        "rest has",
        "'olaf has' through an olaf rest serve (or serve-lb) endpoint, with the same output.",
        "[url] [--threshold n] [--threads n] [--format <json|text>] [audio_file...] | --with-ids [[audio_file audio_identifier]...]",
        &[
            URL,
            opt("--threshold n", "The match_count needed for a match (default: has_min_match_count)."),
            SENT,
            opt("--format <json|text>", "Output format (default: json)."),
        ],
        true,
        &[F::Threads, F::WithIds, F::Format, F::Threshold],
        crate::rest::has,
    )),
];

/// Every command, in the order `olaf help` lists them.
pub static COMMANDS: [Command; 14] = [
    command(
        "to_wav",
        "Converts audio to single channel wav, written next to the input as <name>.wav.",
        "[-f] [--threads n] audio_files...",
        &[FORCE_CONVERT, THREADS],
        true,
        &[F::Threads, F::Force],
        transcode::to_wav,
    ),
    command(
        "to_raw",
        "Converts audio to RAW format (f32le, mono, target_sample_rate) for debugging. Writes olaf_audio_<name>.raw into the current directory.",
        "[-f] [--threads n] audio_files...",
        &[FORCE_CONVERT, THREADS],
        true,
        &[F::Threads, F::Force],
        transcode::to_raw,
    ),
    command(
        "stats",
        "Summarize the indexed collection. File limits never change the totals.",
        "[--files] [--limit n] [--db] [--verbose] [--format human|json|csv]",
        &[
            opt("--files", "List recordings in database order."),
            opt("--limit n", "Show the first n recordings (implies --files)."),
            opt("--db", "Include LMDB page size, tree depth and entry count."),
            opt("--verbose", "Include both --files and --db (also with config verbose=true)."),
            opt("--format human|json|csv", "Output format (default: human). CSV ends with a summary row."),
            opt("-h, --help", "Show this help."),
        ],
        false,
        &[F::Files, F::Limit, F::Db, F::Verbose, F::Format],
        stats::execute,
    ),
    command(
        "store",
        "Use --with-ids - <identifier> for stdin. Extracts and stores fingerprints into an index. If --with-ids is provided, it will store audio with user provided identifiers. Already indexed files are skipped when skip_duplicates is set (default).",
        "[--stdin-format f32le] [-f] [--threads n] [--format <human|csv|json>] [audio_file...] | --with-ids [[audio_file audio_identifier] ...]",
        &[
            opt("-f, --force", "Re-store files that are already indexed."),
            THREADS,
            opt("--format <human|csv|json>", "Per-file summary format on stderr (default: human)."),
        ],
        true,
        &[F::Threads, F::Format, F::Force, F::WithIds],
        files::store,
    ),
    command("config", "Prints the current configuration in use.", "", &[], false, &[], files::config),
    command(
        "query",
        "Use - for stdin. Query for fingerprint matches.",
        "[--stdin-format f32le] [--fragmented] [--threads n] [--format <csv|json>] [audio_file...] | --with-ids [[audio_file audio_identifier]...]",
        &[FRAGMENTED, THREADS, NO_IDENTITY, opt("--format <csv|json>", "Output format (default: csv).")],
        true,
        &[F::Threads, F::Fragmented, F::NoIdentityMatch, F::Format, F::WithIds],
        files::query,
    ),
    command(
        "has",
        "Check whether audio is in the database: a fragmented query per file, a match when the best match_count reaches has_min_match_count (default 20). JSON by default, with the container tags of the matched file.",
        "[--threshold n] [--threads n] [--format <json|text>] [audio_file...] | --with-ids [[audio_file audio_identifier]...]",
        &[opt("--threshold n", "The match_count needed for a match."), THREADS, opt("--format <json|text>", "Output format (default: json).")],
        true,
        &[F::Threads, F::WithIds, F::Format, F::Threshold],
        files::has,
    ),
    command(
        "clear",
        "Delete the database and/or cached fingerprints. Deletes the database files (data.mdb, lock.mdb) and cached fingerprints (*.tdb, *.meta) after confirmation. Other files in those folders are left alone.",
        "[-f]",
        &[opt("-f, --force", "Delete without confirmation prompts.")],
        false,
        &[F::Force],
        clear::execute,
    ),
    command(
        "delete",
        "Delete fingerprints from the database by audio identifier.",
        "[audio_file...] | --with-ids [[audio_file audio_identifier] ...]",
        &[],
        true,
        &[F::WithIds],
        files::delete,
    ),
    command(
        "print",
        "Use - for stdin. Print JSON Lines for one audio file using the configured preset. The axis record precedes peaks and fingerprint hashes. Frame indices are in hops and frequencies are in Hz.",
        "[--stdin-format f32le] [--verbose] audio_file",
        &[opt("--verbose", "Include a spectrum record for every frame.")],
        true,
        &[F::Verbose],
        files::print,
    ),
    command(
        "cache",
        "Use --with-ids - <identifier> for stdin. Extracts fingerprints and caches them in text files for later storage.",
        "[--stdin-format f32le] [-f] [--threads n] audio_files...",
        &[opt("-f, --force", "Re-cache files that are already cached."), opt("--threads n", "The number of threads to use for parallel extraction.")],
        true,
        &[F::Threads, F::Force, F::WithIds],
        cache::cache,
    ),
    command(
        "store_cached",
        "Stores fingerprints cached in text files into the database. After caching fingerprints with 'olaf cache audio_files...' use store_cached to index them.",
        "[-f]",
        &[opt("-f, --force", "Store files that are already indexed (skip_duplicates skips them by default).")],
        false,
        &[F::Force],
        cache::store_cached,
    ),
    command(
        "dedup",
        "Find duplicate audio content in a folder. Each file is stored, then queried against the index with self-matches filtered out.",
        "[-f] [--fragmented] [--threads n] [--skip-store] [--format <human|csv|json>] audio_files...",
        &[
            opt("-f, --force", "Re-store files that are already indexed."),
            FRAGMENTED,
            opt("--threads n", "The number of threads to use (store and query steps)."),
            opt("--skip-store", "Skip the store step (use when the index already contains the folder)."),
            opt("--format <human|csv|json>", "Store records on stderr as with store; query results as csv (human) or json."),
        ],
        true,
        &[F::Threads, F::Fragmented, F::SkipStore, F::Format, F::Force, F::WithIds],
        files::dedup,
    ),
    Command {
        name: "rest",
        description: "REST API: 'serve' a database, 'serve-lb' a load balancer over several, and 'store' / 'query' / 'has' through one of them.",
        help: "<serve|serve-lb|store|query|has> ...",
        options: &[],
        needs_audio_files: false,
        flags: &[],
        accepts_endpoint: false,
        subcommands: &REST_SUBCOMMANDS,
        execute: files::rest_group,
    },
];

/// Is this the stats command (which has its own `--help`)?
pub fn is_stats(cmd: &Command) -> bool {
    cmd.name == "stats"
}
