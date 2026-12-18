//! Replays every case in `rust/app-cases/` against `olaf_rs`.
//!
//! The cases were recorded from the C binary (`olaf_c`), so this test is a
//! differential check: any byte that differs from C fails it. A `[..]` in an
//! expected line matches any text within that line (CPU times, temp paths).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn rust_dir() -> PathBuf {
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

fn line_matches(expected: &str, actual: &str) -> bool {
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

fn text_matches(expected: &str, actual: &str) -> bool {
    let e: Vec<&str> = expected.lines().collect();
    let a: Vec<&str> = actual.lines().collect();
    e.len() == a.len() && e.iter().zip(&a).all(|(e, a)| line_matches(e, a))
}

#[test]
fn every_recorded_case_matches_c() {
    let cases = rust_dir().join("app-cases");
    let script = rust_dir().join("olaf_session.sh");
    let bin = env!("CARGO_BIN_EXE_olaf_rs");
    let mut names: Vec<_> = fs::read_dir(&cases)
        .expect("app-cases folder")
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.extension()? == "toml").then(|| p.file_stem()?.to_str().map(String::from))?
        })
        .collect();
    names.sort();
    assert!(
        names.len() >= 63,
        "expected at least 63 cases, found {}",
        names.len()
    );

    let mut failed = Vec::new();
    for name in &names {
        let read = |ext: &str| fs::read_to_string(cases.join(format!("{name}.{ext}"))).unwrap();
        let args = parse_args(&read("toml"));
        let out = Command::new("sh")
            .arg(&script)
            .arg(bin)
            .args(&args)
            .output()
            .expect("run olaf_session.sh");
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
        "{} of {} cases differ from C:\n{}",
        failed.len(),
        names.len(),
        failed.join("\n")
    );
}

#[test]
fn wildcard_matching() {
    assert!(line_matches("Stored 5 fp's [..]", "Stored 5 fp's in 0.1s"));
    assert!(line_matches("a[..]c[..]e", "abcde"));
    assert!(!line_matches("a[..]c", "abd"));
    assert!(!line_matches("abc", "abcd"));
    assert!(line_matches("[..]", ""));
}
