//! Runs the `no_std` build of the `olaf` crate on the host: the same FFT
//! front end, feature extractor, matcher and in-memory index an ESP32
//! build uses, without the standard library inside the crate.
//!
//! ```text
//! olaf-nostd-check print audio.raw   # fingerprints, as `olaf_mem print`
//! olaf-nostd-check query audio.raw   # matches, as `olaf_mem query`
//! ```
//!
//! Standard output must equal `olaf_mem`'s (see rust/bench/mem_check.sh).

use std::io::Write;

use olaf::config::Config;
use olaf::features::{Features, Status};
use olaf::fp_extractor::hash;
use olaf::matcher::{Match, Matcher};
use olaf::mem::{reference, MemDb};
use olaf::spectral::Spectral;

fn diag(args: std::fmt::Arguments<'_>) {
    eprintln!("{args}");
}

/// `printf("%.Nf")` for finite values.
fn f(v: f32, p: usize) -> String {
    format!("{:.*}", p, v as f64)
}

fn main() {
    olaf::diag::set_sink(diag);
    let args: Vec<String> = std::env::args().collect();
    let (mode, path) = (args[1].as_str(), &args[2]);
    let bytes = std::fs::read(path).expect("audio");
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();

    let config = Config::mem();
    let hop = config.audio_step_size as usize;
    let query = mode == "query";
    let mut features = Features::new(&config, query);
    let mut frontend = Spectral::new(hop, config.sqrt_magnitude).expect("front end");
    let mut db = MemDb::new(reference());
    let out = std::io::stdout();
    let mut out = out.lock();
    let mut matcher = Matcher::new(&config, |m: &Match<'_>| {
        let mut o = std::io::stdout().lock();
        let _ = write!(
            o,
            "{}, {}, {}, ",
            m.match_count,
            f(m.query_start, 2),
            f(m.query_stop, 2)
        );
        let _ = o.write_all(m.path);
        let _ = writeln!(
            o,
            ", {}, {}, {}",
            m.match_identifier,
            f(m.reference_start, 2),
            f(m.reference_stop, 2)
        );
    });
    if !query {
        let _ = writeln!(out, "fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3");
    }

    // The loop of processor::drive, with the file in memory.
    let mut chunks = samples.chunks(hop);
    let mut eof = false;
    loop {
        let status = features.next();
        if status == Status::NeedInput {
            loop {
                if let Some(power) = frontend.next() {
                    features.push(power);
                    break;
                }
                if eof {
                    features.close();
                    break;
                }
                let chunk = chunks.next().unwrap_or(&[]);
                eof = chunk.len() < hop;
                frontend.feed(chunk);
                if eof {
                    frontend.flush();
                }
            }
            continue;
        }
        if status != Status::Ready {
            break;
        }
        let fps = features.fingerprints();
        if fps.is_empty() {
            continue;
        }
        if query {
            matcher.match_fingerprints(&mut db, fps);
        } else {
            for p in fps {
                let _ = writeln!(
                    out,
                    "{}, {}, {}, {}, {}, {}, {}, {}, {}, {}",
                    hash(p),
                    p.time_index1,
                    p.frequency_bin1,
                    f(p.magnitude1, 6),
                    p.time_index2,
                    p.frequency_bin2,
                    f(p.magnitude2, 6),
                    p.time_index3,
                    p.frequency_bin3,
                    f(p.magnitude3, 6)
                );
            }
        }
    }
    if query {
        matcher.print_results(&mut db);
    }
}
