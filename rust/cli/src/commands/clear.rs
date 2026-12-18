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

//! `olaf clear`: deletes the database and cache files Olaf wrote, after
//! confirmation. Other files in those folders are left alone.

use super::Args;
use crate::error::{Error, Result};
use crate::threading::temp_audio_dir;
use crate::zfmt::fixed;
use crate::zprint;

#[derive(Clone, Copy)]
enum Target {
    Db,
    Cache,
    Temp,
}

impl Target {
    fn name(self) -> &'static str {
        match self {
            Target::Db => "db",
            Target::Cache => "cache",
            Target::Temp => "temp",
        }
    }

    fn owns(self, name: &[u8]) -> bool {
        match self {
            Target::Db => name == b"data.mdb" || name == b"lock.mdb",
            Target::Cache => {
                name.ends_with(b".tdb") || name.ends_with(b".meta") || name.ends_with(b".part")
            }
            Target::Temp => name.starts_with(b"olaf_audio_"),
        }
    }
}

/// The regular files of `folder` that belong to `target`, in directory order.
fn owned_files(folder: &str, target: Target) -> std::io::Result<Vec<std::fs::DirEntry>> {
    use std::os::unix::ffi::OsStrExt as _;
    let mut out = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type().is_ok_and(|t| t.is_file()) && target.owns(entry.file_name().as_bytes())
        {
            out.push(entry);
        }
    }
    Ok(out)
}

fn size_mb(folder: &str, target: Target) -> f64 {
    let total: u64 = owned_files(folder, target)
        .unwrap_or_default()
        .iter()
        .filter_map(|e| std::fs::metadata(e.path()).ok())
        .map(|m| m.len())
        .sum();
    total as f64 / (1024.0 * 1024.0)
}

fn clear_target(folder: &str, target: Target) -> Result<usize> {
    let files = match owned_files(folder, target) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            zprint!("{} folder does not exist: {folder}\n", target.name());
            return Ok(0);
        }
        Err(e) => return Err(e.into()),
    };
    for entry in &files {
        std::fs::remove_file(entry.path())?;
    }
    zprint!("Deleted {} file(s) from {folder}\n", files.len());
    Ok(files.len())
}

/// One answer line; `None` at the end of input (abort).
fn confirmed(input: &mut impl std::io::BufRead) -> Result<Option<bool>> {
    let mut line = Vec::new();
    if input.read_until(b'\n', &mut line).map_err(Error::from)? == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    let answer = trim(&line);
    Ok(Some(
        answer.eq_ignore_ascii_case(b"yes") || answer.eq_ignore_ascii_case(b"y"),
    ))
}

fn trim(s: &[u8]) -> &[u8] {
    let mut end = s.len();
    while end > 0 && matches!(s[end - 1], b' ' | b'\t' | b'\r') {
        end -= 1;
    }
    let mut start = 0;
    while start < end && matches!(s[start], b' ' | b'\t' | b'\r') {
        start += 1;
    }
    &s[start..end]
}

fn nothing_deleted() -> Result<()> {
    zprint!("Nothing deleted\n");
    Ok(())
}

pub fn execute(args: &mut Args<'_>) -> Result<()> {
    let config = args.config;
    let (db_folder, cache_folder) = (config.db_folder.as_str(), config.cache_folder.as_str());
    let mut delete_db = args.force;
    let mut delete_cache = args.force;
    if !args.force {
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        zprint!(
            "Proceed with deleting the olaf db ({} MB in {db_folder})? (yes/no)\n",
            fixed(size_mb(db_folder, Target::Db), 0)
        );
        let Some(db) = confirmed(&mut input)? else {
            return nothing_deleted();
        };
        delete_db = db;
        zprint!(
            "Proceed with deleting the olaf cache ({} MB in {cache_folder})? (yes/no)\n",
            fixed(size_mb(cache_folder, Target::Cache), 0)
        );
        let Some(cache) = confirmed(&mut input)? else {
            return nothing_deleted();
        };
        delete_cache = cache;
        if !delete_db && !delete_cache {
            return nothing_deleted();
        }
    }
    if delete_db {
        clear_target(db_folder, Target::Db)?;
    }
    if delete_cache {
        clear_target(cache_folder, Target::Cache)?;
        clear_target(&temp_audio_dir(), Target::Temp)?;
    }
    Ok(())
}
