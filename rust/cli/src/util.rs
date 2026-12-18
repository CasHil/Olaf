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

//! Paths and the audio file list (`olaf_cli_util.zig`): directories are
//! walked and sorted, list files read line by line, every path resolved to
//! its canonical form, which is also the default identifier.

use crate::config::expand_path;
use crate::error::{Error, Result};
use crate::log;

/// An input and its identifier.
#[derive(Clone, Debug)]
pub struct AudioFile {
    pub path: String,
    pub identifier: String,
    /// `--stdin-format f32le`: raw samples on standard input.
    pub raw_pipe: bool,
}

/// Zig's `std.fs.path.basename` on POSIX.
pub fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "";
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

/// Zig's `std.fs.path.extension`: from the last dot of the basename, unless
/// that dot starts the name.
pub fn extension(path: &str) -> &str {
    let name = basename(path);
    match name.rfind('.') {
        Some(0) | None => "",
        Some(i) => &name[i..],
    }
}

/// Zig's `std.fs.path.stem`: the basename without its extension.
pub fn stem(path: &str) -> &str {
    let name = basename(path);
    &name[..name.len() - extension(path).len()]
}

/// Zig's `std.fs.path.dirname` on POSIX.
pub fn dirname(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    let mut end = path.len() - 1;
    while path.as_bytes()[end] == b'/' {
        if end == 0 {
            return None;
        }
        end -= 1;
    }
    while path.as_bytes()[end] != b'/' {
        if end == 0 {
            return None;
        }
        end -= 1;
    }
    if end == 0 && path.as_bytes()[0] == b'/' {
        return Some(&path[..1]);
    }
    if end == 0 {
        return None;
    }
    Some(&path[..end])
}

/// Zig's `std.fs.path.join` of two POSIX paths.
pub fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        return b.to_owned();
    }
    if b.is_empty() {
        return a.to_owned();
    }
    let a_sep = a.ends_with('/');
    let b_sep = b.starts_with('/');
    if a_sep && b_sep {
        format!("{a}{}", &b[1..])
    } else if a_sep || b_sep {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// Zig's `std.fs.path.resolve` for POSIX paths: `.` and `..` folded,
/// separators collapsed, without touching the file system.
#[cfg_attr(windows, allow(dead_code))]
pub fn resolve(base: &str, path: &str) -> String {
    let full = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{base}/{path}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

/// The path with symlinks resolved when it exists, else the absolute path
/// (`canonicalPath`).
pub fn canonical_path(path: &str) -> Result<String> {
    if let Some(p) = realpath(path) {
        return Ok(p);
    }
    absolute_path(path)
}

/// `std.fs.realpath`: the path with symlinks resolved, if it exists. On
/// Windows without the `\\?\` prefix Rust adds (as Zig gives it).
pub fn realpath(path: &str) -> Option<String> {
    let p = std::fs::canonicalize(path).ok()?;
    let p = p.to_string_lossy();
    if cfg!(windows) {
        if let Some(unc) = p.strip_prefix(r"\\?\UNC\") {
            return Some(format!(r"\\{unc}"));
        }
        if let Some(local) = p.strip_prefix(r"\\?\") {
            return Some(local.to_owned());
        }
    }
    Some(p.into_owned())
}

/// The absolute form of `path` without touching the file system
/// (`std.fs.path.resolve` against the working folder).
#[cfg(windows)]
pub fn absolute_path(path: &str) -> Result<String> {
    Ok(std::path::absolute(path)?.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
pub fn absolute_path(path: &str) -> Result<String> {
    if path.starts_with('/') {
        return Ok(resolve("/", path));
    }
    let cwd = std::env::current_dir()?;
    Ok(resolve(&cwd.to_string_lossy(), path))
}

pub fn is_audio_file(path: &str, allowed: &[String]) -> bool {
    let ext = extension(path);
    allowed.iter().any(|a| a.eq_ignore_ascii_case(ext))
}

pub fn is_list_file(path: &str) -> bool {
    let ext = extension(path);
    [".txt", ".csv", ".tsv"]
        .iter()
        .any(|l| l.eq_ignore_ascii_case(ext))
}

pub fn append_audio_file(files: &mut Vec<AudioFile>, path: &str, identifier: Option<&str>) {
    files.push(AudioFile {
        path: path.to_owned(),
        identifier: identifier.unwrap_or(path).to_owned(),
        raw_pipe: false,
    });
}

/// `--with-ids file id`: the file must be an audio file.
pub fn audio_file_with_id(
    home: Option<&str>,
    path: &str,
    identifier: &str,
    files: &mut Vec<AudioFile>,
    allowed: &[String],
) -> Result<()> {
    let expanded = canonical_path(&expand_path(home, path)?)?;
    let meta = match std::fs::metadata(&expanded) {
        Ok(m) => m,
        Err(e) => {
            log::err_scoped(format_args!("Could not find: {expanded}\n"));
            return Err(e.into());
        }
    };
    if meta.is_file() {
        if is_audio_file(&expanded, allowed) {
            append_audio_file(files, &expanded, Some(identifier));
            return Ok(());
        }
        log::err_scoped(format_args!("File is not an audio file: {expanded}\n"));
        return Err(Error::NotAudioFile);
    }
    if meta.is_dir() {
        log::err_scoped(format_args!("Directories are not supported: {expanded}\n"));
        return Err(Error::DirectoryNotSupported);
    }
    log::err_scoped(format_args!("Unsupported file type: {expanded}\n"));
    Err(Error::UnsupportedFileType)
}

/// Where a path came from when it was read from a list file.
#[derive(Clone, Copy)]
struct ListLine<'a> {
    list: &'a str,
    line: usize,
}

/// Adds the audio files named by a command-line argument: a file, a
/// directory (walked, sorted) or a list file.
pub fn audio_file_list(
    home: Option<&str>,
    arg: &str,
    files: &mut Vec<AudioFile>,
    allowed: &[String],
) -> Result<()> {
    add_path(home, arg, files, allowed, None)
}

fn add_path(
    home: Option<&str>,
    arg: &str,
    files: &mut Vec<AudioFile>,
    allowed: &[String],
    from_list: Option<ListLine<'_>>,
) -> Result<()> {
    let expanded = canonical_path(&expand_path(home, arg)?)?;
    let meta = match std::fs::metadata(&expanded) {
        Ok(m) => m,
        Err(e) => {
            if let Some(l) = from_list {
                log::err_scoped(format_args!(
                    "{}:{}: could not find {expanded}, skipping",
                    l.list, l.line
                ));
                return Ok(());
            }
            log::err_scoped(format_args!("Could not find: {expanded}"));
            return Err(e.into());
        }
    };
    if meta.is_dir() {
        return add_directory(&expanded, files, allowed);
    }
    if meta.is_file() {
        if is_list_file(&expanded) {
            if let Some(l) = from_list {
                log::err_scoped(format_args!(
                    "{}:{}: nested list {expanded} is not supported, skipping",
                    l.list, l.line
                ));
                return Ok(());
            }
            return add_list(home, &expanded, files, allowed);
        }
        if is_audio_file(&expanded, allowed) {
            append_audio_file(files, &expanded, None);
            return Ok(());
        }
        if let Some(l) = from_list {
            log::err_scoped(format_args!(
                "{}:{}: not an audio file {expanded}, skipping",
                l.list, l.line
            ));
            return Ok(());
        }
        log::err_scoped(format_args!("File is not an audio file: {expanded}"));
        return Err(Error::NotAudioFile);
    }
    Ok(())
}

/// Every non-hidden audio file below `dir`, sorted by path. Symlinked
/// files count by their target; symlinked directories are not followed.
fn add_directory(dir: &str, files: &mut Vec<AudioFile>, allowed: &[String]) -> Result<()> {
    let start = files.len();
    walk(dir, "", files, allowed)?;
    files[start..].sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    Ok(())
}

fn walk(root: &str, rel: &str, files: &mut Vec<AudioFile>, allowed: &[String]) -> Result<()> {
    let dir = if rel.is_empty() {
        root.to_owned()
    } else {
        join(root, rel)
    };
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type()?;
        let entry_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if kind.is_dir() {
            walk(root, &entry_rel, files, allowed)?;
            continue;
        }
        if !kind.is_file() && !kind.is_symlink() {
            continue;
        }
        if name.starts_with('.') || !is_audio_file(&entry_rel, allowed) {
            continue;
        }
        let full = join(root, &entry_rel);
        if kind.is_symlink() {
            match std::fs::metadata(&full) {
                Ok(m) if m.is_file() => {}
                _ => continue,
            }
            let target = canonical_path(&full)?;
            append_audio_file(files, &target, None);
        } else {
            append_audio_file(files, &full, None);
        }
    }
    Ok(())
}

fn add_list(
    home: Option<&str>,
    list_path: &str,
    files: &mut Vec<AudioFile>,
    allowed: &[String],
) -> Result<()> {
    let content = std::fs::read(list_path)?;
    if content.len() > 10 * 1024 * 1024 {
        return Err(Error::StreamTooLong);
    }
    let content = String::from_utf8_lossy(&content).into_owned();
    for (i, line) in content.split('\n').enumerate() {
        let trimmed = line.trim_matches(|c| c == ' ' || c == '\t' || c == '\r');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let from_list = ListLine {
            list: list_path,
            line: i + 1,
        };
        if !path_exists(home, trimmed)? {
            if let Some((identifier, path)) = split_list_line(trimmed) {
                if path_exists(home, path)? {
                    add_path_with_id(home, path, identifier, files, allowed, from_list)?;
                    continue;
                }
            }
        }
        add_path(home, trimmed, files, allowed, Some(from_list))?;
    }
    Ok(())
}

fn path_exists(home: Option<&str>, path: &str) -> Result<bool> {
    Ok(std::fs::metadata(expand_path(home, path)?).is_ok())
}

/// `identifier<sep>audio_file`, split at the first tab, comma or space.
pub fn split_list_line(line: &str) -> Option<(&str, &str)> {
    let sep = line.find(['\t', ',', ' '])?;
    let identifier = unquote(line[..sep].trim_matches(|c| c == ' ' || c == '\t'));
    let path = unquote(line[sep + 1..].trim_matches(|c| c == ' ' || c == '\t'));
    if identifier.is_empty() || path.is_empty() {
        return None;
    }
    Some((identifier, path))
}

fn unquote(field: &str) -> &str {
    if field.len() >= 2 && field.starts_with('"') && field.ends_with('"') {
        return &field[1..field.len() - 1];
    }
    field
}

fn add_path_with_id(
    home: Option<&str>,
    path: &str,
    identifier: &str,
    files: &mut Vec<AudioFile>,
    allowed: &[String],
    l: ListLine<'_>,
) -> Result<()> {
    let expanded = canonical_path(&expand_path(home, path)?)?;
    let Ok(meta) = std::fs::metadata(&expanded) else {
        log::err_scoped(format_args!(
            "{}:{}: could not find {expanded}, skipping",
            l.list, l.line
        ));
        return Ok(());
    };
    if !meta.is_file() || !is_audio_file(&expanded, allowed) {
        log::err_scoped(format_args!(
            "{}:{}: not an audio file {expanded}, skipping",
            l.list, l.line
        ));
        return Ok(());
    }
    append_audio_file(files, &expanded, Some(identifier));
    Ok(())
}

/// Date of the executable for the help banner (`getFileModificationDate`).
pub fn modification_date(path: &str) -> Option<(i64, u32, u32)> {
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?;
    let secs = mtime.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(civil_from_days((secs / 86_400) as i64))
}

/// Days since 1970-01-01 to (year, month, day).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Fills `out` from the operating system's random source; false when it
/// is not available.
#[cfg(unix)]
pub fn random_bytes(out: &mut [u8]) -> bool {
    // In every libc this runs on (glibc, musl, macOS and the BSDs), though
    // the libc crate leaves it out for musl.
    extern "C" {
        fn getentropy(buf: *mut core::ffi::c_void, len: usize) -> core::ffi::c_int;
    }
    // SAFETY: out is a valid buffer of its length (at most 256 bytes).
    out.len() <= 256 && unsafe { getentropy(out.as_mut_ptr().cast(), out.len()) } == 0
}

/// Fills `out` from the operating system's random source; false when it
/// is not available.
#[cfg(windows)]
pub fn random_bytes(out: &mut [u8]) -> bool {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(alg: *mut core::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    let Ok(len) = u32::try_from(out.len()) else {
        return false;
    };
    // SAFETY: out is a valid buffer of len bytes.
    unsafe {
        BCryptGenRandom(
            core::ptr::null_mut(),
            out.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        ) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zig_path_rules() {
        assert_eq!(extension("/a/b.mp3"), ".mp3");
        assert_eq!(extension("/a/.hidden"), "");
        assert_eq!(extension("/a/x."), ".");
        assert_eq!(stem("/a/b.tar.gz"), "b.tar");
        assert_eq!(dirname("/a/b"), Some("/a"));
        assert_eq!(dirname("/a"), Some("/"));
        assert_eq!(dirname("a"), None);
        assert_eq!(join("/a/", "b"), "/a/b");
        assert_eq!(resolve("/x/y", "../z/./w"), "/x/z/w");
        assert_eq!(split_list_line("id, \"/p q\""), Some(("id", "/p q")));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_805), (2026, 12, 18));
    }
}
