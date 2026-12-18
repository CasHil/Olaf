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

//! Shared by the tests that replay cases recorded from the C build.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn rust_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn parse_args(toml: &str) -> Vec<String> {
    let line = toml
        .lines()
        .find(|l| l.starts_with("args = ["))
        .expect("case has an args line");
    let mut args = Vec::new();
    let mut chars = line["args = [".len()..].chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut arg = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => arg.push('\n'),
                    Some('t') => arg.push('\t'),
                    Some(other) => arg.push(other),
                    None => panic!("dangling escape in {line}"),
                },
                _ => arg.push(c),
            }
        }
        args.push(arg);
    }
    args
}

pub fn line_matches(expected: &str, actual: &str) -> bool {
    let mut parts = expected.split("[..]");
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = actual.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    for (i, part) in parts.iter().enumerate() {
        if i + 1 == parts.len() {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.is_empty()
}

pub fn text_matches(expected: &str, actual: &str) -> bool {
    let e: Vec<&str> = expected.lines().collect();
    let a: Vec<&str> = actual.lines().collect();
    e.len() == a.len() && e.iter().zip(&a).all(|(e, a)| line_matches(e, a))
}

/// Replays every case in `rust/<folder>/` against `bin` through
/// `rust/olaf_session.sh`; there must be at least `min` cases.
#[allow(dead_code)] // Not every test binary that includes this module uses it.
pub fn replay(folder: &str, bin: &str, min: usize) {
    replay_with(&rust_dir().join("olaf_session.sh"), folder, bin, min, &[]);
}

/// Replays every case in `rust/<folder>/` against `bin` through `script`,
/// except the cases named in `pending`; there must be at least `min` cases.
pub fn replay_with(script: &Path, folder: &str, bin: &str, min: usize, pending: &[&str]) {
    let cases = rust_dir().join(folder);
    let mut names: Vec<_> = fs::read_dir(&cases)
        .expect("cases folder")
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.extension()? == "toml").then(|| p.file_stem()?.to_str().map(String::from))?
        })
        .collect();
    names.sort();
    assert!(
        names.len() >= min,
        "expected at least {min} cases in {folder}, found {}",
        names.len()
    );

    let mut failed = Vec::new();
    for name in names.iter().filter(|n| !pending.contains(&n.as_str())) {
        let read = |ext: &str| fs::read_to_string(cases.join(format!("{name}.{ext}"))).unwrap();
        let args = parse_args(&read("toml"));
        let out = Command::new("sh")
            .arg(script)
            .arg(bin)
            .args(&args)
            .output()
            .expect("run the session script");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !out.status.success()
            || !text_matches(&read("stdout"), &stdout)
            || !text_matches(&read("stderr"), &stderr)
        {
            failed.push(format!("{name}\n--- stdout\n{stdout}--- stderr\n{stderr}"));
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {} cases differ from the recording:\n{}",
        failed.len(),
        names.len(),
        failed.join("\n")
    );
}
