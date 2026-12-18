//! `olaf_rs`: the Rust port of the standalone raw-audio CLI `olaf_c`
//! (`src/olaf.c`). Arguments, output and exit codes match the C program.
//!
//! ```text
//! olaf_rs store audio.raw name [audio.raw name]...
//! olaf_rs query audio.raw name [audio.raw name]...   (or raw audio on stdin)
//! olaf_rs print audio.raw name | delete audio.raw name
//! olaf_rs stats | has name... | name_to_id name | store_cached cache.csv...
//! ```

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;

use olaf::cfmt::fx;
use olaf::config::Config;
use olaf::cprint;
use olaf::db::{identifier_id, Db};
use olaf::out;
use olaf::processor::{process, Mode, Runner};
use olaf::writers;

fn print_help(message: &str) -> ! {
    eprint!("{message}");
    eprintln!("\tolaf_c [query audio.raw audio.wav | print audio.raw audio.wav |store [raw_audio.raw audio.wav]... | stats | name_to_id file_name.mp3 | delete raw_audio.raw audio.wav ]");
    out::exit(-10)
}

fn perror(what: &str, error: &std::io::Error) {
    let text = error.to_string();
    // Rust appends " (os error N)"; perror prints only the message.
    let text = text.split(" (os error").next().unwrap_or(&text);
    eprintln!("{what}: {text}");
}

fn stats() -> ! {
    let config = Config::default_desktop();
    let mut db = Db::new(&config.db_folder, true);
    db.stats();
    db.destroy();
    out::exit(0)
}

fn has(args: &[OsString]) -> ! {
    let config = Config::default_desktop();
    let mut db = Db::new(&config.db_folder, true);
    cprint!("audio file path; internal identifier; duration (s); fingerprints (#)\n");
    for arg in &args[2..] {
        let path = arg.as_bytes();
        let id = identifier_id(path);
        out::write_bytes(path);
        if db.has_meta_data(id) {
            let row = db.find_meta_data(id).unwrap_or_default();
            cprint!(";{};{};{}\n", id, fx(row.duration, 3), row.fingerprints);
        } else {
            cprint!(";;;\n");
        }
    }
    db.destroy();
    out::exit(0)
}

fn store_cached(args: &[OsString]) -> ! {
    let config = Config::default_desktop();
    let mut db = Db::new(&config.db_folder, false);
    for arg in &args[2..] {
        writers::store_cached(&mut db, &config, &arg.to_string_lossy());
    }
    db.destroy();
    out::exit(0)
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.len() < 2 {
        print_help("No filename given\n");
    }
    let mut config = Config::default_desktop();
    let command = args[1].as_bytes();
    let mode = match command {
        b"store" => Mode::Store,
        b"query" => Mode::Query,
        b"delete" => Mode::Delete,
        b"print" => Mode::Print,
        b"name_to_id" => {
            let name = args.get(2).map(|a| a.as_bytes()).unwrap_or(b"");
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
    let Some(mut runner) = Runner::new(mode, config) else {
        perror(
            "Olaf runner",
            &std::io::Error::from_raw_os_error(libc::EINVAL),
        );
        out::exit(1)
    };

    let mut jobs: Vec<(Option<&str>, &[u8])> = Vec::new();
    let raw_paths: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if from_stdin {
        eprintln!("Start listening for incoming raw audio samples piped in over STDIN.");
        jobs.push((None, b"stdin"));
    } else {
        if args.len() % 2 == 1 {
            eprintln!("Error: You need to provide converted raw audio and the original file name, for example:\n\tolaf query audio.raw original_filename.mp3");
            runner.destroy();
            out::exit(-3);
        }
        let mut i = 2;
        while i + 1 < args.len() {
            jobs.push((Some(raw_paths[i].as_str()), args[i + 1].as_bytes()));
            i += 2;
        }
    }

    for (raw, orig) in jobs {
        match process(&mut runner, raw, orig) {
            Err(e) => {
                perror("Olaf stream processor", &e);
                runner.destroy();
                out::exit(1);
            }
            Ok(Err(())) => {
                eprintln!("Error reading FFT features");
                runner.abort();
                out::exit(1);
            }
            Ok(Ok(_)) => {}
        }
    }
    runner.destroy();
    out::exit(0)
}
