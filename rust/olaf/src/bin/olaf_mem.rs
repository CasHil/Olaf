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

//! `olaf_mem`: the Rust port of `olaf_c` built with the in-memory index
//! (`make mem`, `src/olaf.c` compiled with `-Dmem`).
//!
//! It uses the embedded settings (`olaf_config_mem`) and matches against the
//! reference compiled into the program (`src/olaf_fp_ref_mem.h`, see
//! `build.rs`). `store` prints a new reference header to standard output:
//!
//! ```text
//! olaf_mem store audio.raw 1051039 > reference.h
//! OLAF_FP_REF_MEM=$PWD/reference.h cargo build --release --bin olaf_mem
//! olaf_mem query excerpt.raw excerpt
//! ```
//!
//! Arguments, output and exit codes match the C program.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;

use olaf::config::Config;
use olaf::cprint;
use olaf::mem::MemDb;
use olaf::meta::identifier_id;
use olaf::out;
use olaf::processor::{process, Backend, Mode, Runner};
use olaf::writers;

fn print_help(message: &str) -> ! {
    eprint!("{message}");
    eprintln!("\tolaf_c [query audio.raw audio.wav | print audio.raw audio.wav |store [raw_audio.raw audio.wav]... | stats | name_to_id file_name.mp3 | delete raw_audio.raw audio.wav ]");
    out::exit(-10)
}

fn perror(what: &str, error: &std::io::Error) {
    let text = error.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    eprintln!("{what}: {text}");
}

fn open() -> MemDb<'static> {
    <MemDb<'static> as Backend>::open("", true)
}

fn stats() -> ! {
    let _config = Config::default_desktop();
    let db = open();
    let mut text = String::new();
    let _ = db.write_stats(&mut text);
    cprint!("{text}");
    out::exit(0)
}

fn has(args: &[OsString]) -> ! {
    let _config = Config::default_desktop();
    let _db = open();
    cprint!("audio file path; internal identifier; duration (s); fingerprints (#)\n");
    // The memory index has no metadata to look up.
    for arg in &args[2..] {
        out::write_bytes(arg.as_bytes());
        cprint!(";;;\n");
    }
    out::exit(0)
}

fn store_cached(args: &[OsString]) -> ! {
    let config = Config::default_desktop();
    let mut db = open();
    for arg in &args[2..] {
        writers::store_cached(&mut db, &config, &arg.to_string_lossy());
    }
    out::exit(0)
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.len() < 2 {
        print_help("No filename given\n");
    }
    eprintln!("Info: using the mem configuration");
    let mut config = Config::mem();
    let command = args[1].as_bytes();
    let mode = match command {
        b"store" => Mode::Store,
        b"query" => Mode::Query,
        b"delete" => Mode::Delete,
        b"print" => Mode::Print,
        b"name_to_id" => {
            let name = args.get(2).map_or(b"".as_slice(), |a| a.as_bytes());
            cprint!("{}\n", identifier_id(name));
            out::exit(0)
        }
        b"stats" => stats(),
        b"has" => has(&args),
        b"store_cached" => store_cached(&args),
        _ => {
            eprintln!("{} Unknown command: ", args[1].to_string_lossy());
            print_help("Unknown command\n");
        }
    };

    let from_stdin = mode == Mode::Query && args.len() == 2;
    if from_stdin {
        config.print_result_every = 3.0;
        config.keep_matches_for = 10.0;
    }
    let Some(mut runner) = Runner::<MemDb<'static>>::new(mode, config) else {
        perror(
            "Olaf runner",
            &std::io::Error::from_raw_os_error(libc::EINVAL),
        );
        out::exit(1)
    };

    let raw_paths: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let mut jobs: Vec<(Option<&str>, &[u8])> = Vec::new();
    if from_stdin {
        eprintln!("Start listening for incoming raw audio samples piped in over STDIN.");
        jobs.push((None, b"stdin"));
    } else {
        if args.len() % 2 == 1 {
            eprintln!("Error: You need to provide converted raw audio and the original file name, for example:\n\tolaf query audio.raw original_filename.mp3");
            out::exit(-3);
        }
        for (raw, orig) in raw_paths[2..]
            .chunks_exact(2)
            .zip(args[2..].chunks_exact(2))
        {
            jobs.push((Some(raw[0].as_str()), orig[1].as_bytes()));
        }
    }
    for (raw, orig) in jobs {
        match process(&mut runner, raw, orig) {
            Err(e) => {
                perror("Olaf stream processor", &e);
                out::exit(1);
            }
            Ok(Err(())) => {
                eprintln!("Error reading FFT features");
                out::exit(1);
            }
            Ok(Ok(_)) => {}
        }
    }
    out::exit(0)
}
