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

//! The embedded code against output recorded from the C build
//! (`rust/bench/record_embedded_cases.sh`):
//!
//! * every case in `rust/mem-cases/` against `olaf_mem`;
//! * the ESP32 sketch's audio loop ([`olaf::listener::Listener`]) against the
//!   sketch's C code (`rust/esp32/host/sketch_host.c`) on the fixtures, with
//!   the reference in `rust/esp32-cases/reference.h`.

mod common;

use std::fmt::Write as _;
use std::fs;
use std::process::Command;

use olaf::cfmt::fx;
use olaf::config::Config;
use olaf::listener::{i16_sample, Listener};
use olaf::matcher::Match;
use olaf::mem::{MemDb, Reference};

#[test]
fn every_recorded_mem_case_matches_c() {
    common::replay("mem-cases", env!("CARGO_BIN_EXE_olaf_mem"), 29);
}

/// The value after `name =` in a C header, up to the `;`.
fn assignment<'t>(text: &'t str, name: &str) -> &'t str {
    let at = text.find(name).expect(name) + name.len();
    let rest = text[at..].trim_start().strip_prefix('=').expect("=");
    rest[..rest.find(';').expect(";")].trim()
}

/// The fingerprints and metadata of a header `olaf_mem store` printed.
fn parse_reference(text: &str) -> (Vec<u64>, u32, Vec<u8>, f64) {
    let start = text.find("olaf_db_mem_fps[] = {").expect("fps") + 21;
    let end = start + text[start..].find('}').expect("}");
    let fps = text[start..end]
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.parse().expect("fingerprint"))
        .collect();
    let id = assignment(text, "olaf_db_mem_audio_id")
        .parse()
        .expect("id");
    let path = assignment(text, "olaf_db_mem_audio_path")
        .trim_matches('"')
        .as_bytes()
        .to_vec();
    let duration = assignment(text, "olaf_db_mem_audio_duration")
        .parse()
        .expect("duration");
    (fps, id, path, duration)
}

/// A fixture as signed 16-bit samples at 1/40 of full scale, as the
/// recording script made them.
fn fixture_s16(name: &str) -> Vec<i16> {
    let ogg = common::rust_dir()
        .join("fixtures")
        .join(format!("{name}.ogg"));
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&ogg)
        .args(["-ac", "1", "-ar", "16000", "-f", "f32le", "-"])
        .output()
        .expect("run ffmpeg");
    assert!(out.status.success(), "ffmpeg failed on {name}");
    out.stdout
        .chunks_exact(4)
        .map(|b| {
            let x = f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            #[expect(clippy::cast_possible_truncation, reason = "clamped to the i16 range")]
            let s = (x * 32768.0 / 40.0)
                .round_ties_even()
                .clamp(-32768.0, 32767.0) as i16;
            s
        })
        .collect()
}

/// What the sketch prints for `samples`: results and diagnostics in order.
fn listen(reference: Reference<'_>, samples: &[i16]) -> String {
    let config = Config::esp_32();
    let ((), captured) = olaf::out::capture(|| {
        let db = MemDb::new(reference);
        let on_result = |m: &Match<'_>| {
            let path = String::from_utf8_lossy(m.path);
            olaf::out::eprint_line(format_args!(
                "{}, {}, {}, {path}, {}, {}, {}",
                m.match_count,
                fx(m.query_start, 2),
                fx(m.query_stop, 2),
                m.match_identifier,
                fx(m.reference_start, 2),
                fx(m.reference_stop, 2)
            ));
        };
        let mut listener = Listener::new(&config, db, on_result).expect("ESP32 settings");
        // 64-byte reads, as the sketch's i2s_read.
        for chunk in samples.chunks(32) {
            let block: Vec<f32> = chunk.iter().map(|&s| i16_sample(s, 40)).collect();
            listener.push(&block);
            if listener.failed() {
                break;
            }
        }
    });
    captured.stderr
}

#[test]
fn the_esp32_sketch_loop_matches_c() {
    let cases = common::rust_dir().join("esp32-cases");
    let header = fs::read_to_string(cases.join("reference.h")).expect("reference.h");
    let (fps, audio_id, audio_path, audio_duration) = parse_reference(&header);
    let reference = Reference {
        fps: &fps,
        audio_id,
        audio_path: &audio_path,
        audio_duration,
    };
    let mut failed = String::new();
    let mut matched = 0;
    for name in ["drese-midi", "vibe-ace", "hungarian-dance", "solo-trumpet"] {
        let samples = fixture_s16(name);
        let excerpt = &samples[32_000.min(samples.len())..160_000.min(samples.len())];
        for (case, input) in [
            (name.to_string(), &samples[..]),
            (format!("{name}.excerpt"), excerpt),
        ] {
            let recorded = fs::read_to_string(cases.join(format!("{case}.out"))).expect("case");
            // The sketch has no HOME. This test runs the std build, which
            // reads HOME and so has nothing to say about it.
            let expected = recorded
                .strip_prefix("No home directory found, will use './db' as db folder")
                .expect("the sketch's first line");
            let actual = listen(reference, input);
            matched += actual
                .lines()
                .filter(|l| l.starts_with(|c: char| ('1'..='9').contains(&c)))
                .count();
            if actual != expected {
                let _ = write!(
                    failed,
                    "{case}\n--- expected\n{expected}--- actual\n{actual}"
                );
            }
        }
    }
    assert!(failed.is_empty(), "differs from the C sketch:\n{failed}");
    assert!(
        matched > 0,
        "no case matched: the check would not see a broken matcher"
    );
}
