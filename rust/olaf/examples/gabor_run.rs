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

//! Rust side of `rust/bench/gabor/gabor_check.sh`, with the same arguments
//! and output as `gabor_c.c`.

use std::fs::File;
use std::io::{self, Read, Write};

use olaf::cfmt::g;
use olaf::config::Config;
use olaf::db::Db;
use olaf::gabor::{self, diagnostics, GaborConfig, Mode, Settings};
use olaf::geometry::{AlignmentResult, Lookup};

/// Reads like `fread(samples, 4, n, file)`: whole floats until full or EOF.
fn reader(mut r: impl Read) -> impl FnMut(&mut [f32]) -> i32 {
    move |out: &mut [f32]| {
        let mut bytes = vec![0u8; out.len() * 4];
        let mut got = 0;
        while got < bytes.len() {
            match r.read(&mut bytes[got..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => got += n,
            }
        }
        for (o, b) in out.iter_mut().zip(bytes[..got / 4 * 4].chunks_exact(4)) {
            *o = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        }
        i32::try_from(got / 4).unwrap_or(-1)
    }
}

fn report(r: &AlignmentResult, path: &[u8], step: f64) {
    let mut out = io::stdout().lock();
    let _ = write!(
        out,
        "match id={} count={} q={}..{} tf={} pf={} off={} cov={} score={} amb={} alt={},{} path=",
        r.id,
        r.count,
        r.query_start,
        r.query_stop,
        g(r.time_factor, 17),
        g(r.pitch_factor, 17),
        g(r.offset, 17),
        g(r.coverage, 17),
        g(r.score, 17),
        u8::from(r.ambiguous),
        g(r.alternative_offset, 17),
        g(r.alternative_score, 17)
    );
    let _ = out.write_all(path);
    let _ = writeln!(out, " step={}", g(step, 17));
}

fn lookup(n: i32) -> Lookup {
    match n {
        1 => Lookup::AnchorWindow,
        2 => Lookup::ExactGeometry,
        3 => Lookup::RatioWindow,
        4 => Lookup::Adaptive,
        5 => Lookup::Bounded,
        _ => Lookup::Broad,
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one command per branch, as in gabor_c.c"
)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        std::process::exit(2);
    }
    let (cmd, preset) = (args[1].as_str(), args[2].as_str());
    let mut c = Config::default_desktop();
    // olaf (diagnostics only) keeps the default settings.
    let mut gc = GaborConfig::apply_preset(preset, &mut c)
        .unwrap_or_else(|| GaborConfig::preset("gabor-triplet").expect("a preset"));
    if let Ok(l) = std::env::var("OLAF_LOOKUP") {
        gc.lookup = lookup(l.parse().expect("a lookup number"));
    }
    gc.candidates = std::env::var_os("OLAF_CANDIDATES").is_some();
    let var = |name: &str| std::env::var(name).ok();
    if let Some(v) = var("OLAF_MAX_RESULTS") {
        c.max_results = v.parse().expect("a count");
    }
    if let Some(v) = var("OLAF_MIN_MATCH") {
        c.min_match_count = v.parse().expect("a count");
    }
    if let Some(v) = var("OLAF_KEEP_FOR") {
        c.keep_matches_for = v.parse().expect("seconds");
    }
    if let Some(v) = var("OLAF_EVERY") {
        c.print_result_every = v.parse().expect("seconds");
    }
    let profile = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    if cmd == "diag" {
        let file = File::open(&args[3]).expect("input");
        let mut stdout = io::stdout().lock();
        let ok = diagnostics::print_index(
            &c,
            &mut reader(file),
            preset,
            profile,
            gc.bands,
            gc.low,
            gc.high,
            gc.reference,
            gc.index_triplets,
            args.len() > 4,
            &mut stdout,
        );
        println!("ok={}", u8::from(ok));
        return;
    }
    if cmd == "cache" {
        let file = File::open(&args[3]).expect("input");
        let mut cache = File::create(&args[4]).expect("cache");
        let mut meta = File::create(&args[5]).expect("meta");
        let stats = gabor::run(
            &gc,
            &c,
            &mut reader(file),
            Some(&args[3]),
            &args[3],
            Settings::Cache(&mut cache, &mut meta),
            None,
        );
        let s = stats.unwrap_or_default();
        println!(
            "ok={} fingerprints={} duration={}",
            u8::from(stats.is_some()),
            s.fingerprints,
            g(s.duration, 17)
        );
        return;
    }
    let query = cmd == "query";
    let mode = if query {
        Mode::Query
    } else if cmd == "delete" {
        Mode::Delete
    } else {
        Mode::Store
    };
    let mut db = Db::new(&args[3], query);
    let mut i = 4;
    while i < args.len() {
        if query && args[i] == "live" {
            i += 1;
            continue;
        }
        let live = query && args.get(i + 1).is_some_and(|a| a == "live");
        let file = File::open(&args[i]).expect("input");
        let mut cb = report;
        let stats = gabor::run(
            &gc,
            &c,
            &mut reader(file),
            (!live).then_some(args[i].as_str()),
            &args[i],
            Settings::Index(mode, &mut db),
            Some(&mut cb),
        );
        let s = stats.unwrap_or_default();
        println!(
            "{} ok={} fingerprints={} duration={}",
            args[i],
            u8::from(stats.is_some()),
            s.fingerprints,
            g(s.duration, 17)
        );
        i += 1;
    }
    db.destroy();
}
