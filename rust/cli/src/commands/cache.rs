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

//! `olaf cache` (fingerprints into text files) and `olaf store_cached`
//! (those files into the database).

use super::Args;
use crate::audio::Stream;
use crate::error::{Error, Result};
use crate::session::{self, CacheMeta, CachedFile};
use crate::threading::for_each_parallel;
use crate::util::AudioFile;
use crate::zprint;

pub fn cache(args: &mut Args<'_>) -> Result<()> {
    if args.audio_files.is_empty() {
        zprint!("No audio files provided to cache.\n");
        return Ok(());
    }
    let (config, force) = (args.config, args.force);
    let failures = for_each_parallel(
        &args.audio_files,
        args.threads,
        |f| f.path.as_str(),
        |file, index, total| cache_file(file, config, force, index, total),
    );
    if failures > 0 {
        return Err(Error::ProcessingFailed);
    }
    Ok(())
}

fn nonce_hex() -> String {
    let mut bytes = [0u8; 12];
    // SAFETY: bytes is a valid buffer of its length.
    let n = unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) };
    if n != bytes.len() as isize {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        bytes.copy_from_slice(&t.to_le_bytes()[..12]);
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn cache_file(
    file: &AudioFile,
    config: &crate::config::Config,
    force: bool,
    index: usize,
    total: usize,
) -> Result<()> {
    let id = session::name_to_id(&file.identifier);
    let folder = crate::config::expand_path(config.home.as_deref(), &config.cache_folder)?;
    std::fs::create_dir_all(&folder)?;
    let cache_path = format!("{folder}/{id}.tdb");
    let meta_path = format!("{folder}/{id}.meta");
    // Both files are only renamed into place when complete.
    let complete = std::fs::metadata(&cache_path).is_ok() && std::fs::metadata(&meta_path).is_ok();
    if complete && !force {
        let meta = session::read_cache_meta(&meta_path)?.ok_or(Error::MalformedCacheFile)?;
        if meta.profile.as_deref() != Some(session::extraction_profile(config).as_str()) {
            return Err(Error::ExtractionProfileMismatch);
        }
        zprint!(
            "{}/{}, {}, {cache_path}, SKIPPED: cache file already present\n",
            index + 1,
            total,
            file.path
        );
        return Ok(());
    }
    let mut stream = Stream::open(file, config)?;
    // Written as .part files and renamed when complete, .meta first, so an
    // interrupted run never leaves an entry that later runs would skip.
    let nonce = nonce_hex();
    let cache_part = format!("{cache_path}.{nonce}.part");
    let meta_part = format!("{meta_path}.{nonce}.part");
    let result = session::cache_to_files(
        &mut stream,
        &file.identifier,
        config,
        &cache_part,
        &meta_part,
    )
    .and_then(|()| std::fs::rename(&meta_part, &meta_path).map_err(Error::from))
    .and_then(|()| std::fs::rename(&cache_part, &cache_path).map_err(Error::from));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&cache_part);
        let _ = std::fs::remove_file(&meta_part);
        return Err(e);
    }
    zprint!("{}/{}, {}, {cache_path}\n", index + 1, total, file.path);
    Ok(())
}

struct Entry {
    cache_path: String,
    meta: CacheMeta,
}

pub fn store_cached(args: &mut Args<'_>) -> Result<()> {
    use std::os::unix::ffi::OsStrExt as _;
    let config = args.config;
    let folder = crate::config::expand_path(config.home.as_deref(), &config.cache_folder)?;
    let dir = match std::fs::read_dir(&folder) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            zprint!("Cache folder does not exist: {folder}\n");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    let mut entries = Vec::new();
    let mut warnings = 0;
    for entry in dir {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.as_bytes();
        if !entry.file_type().is_ok_and(|t| t.is_file()) || !name.ends_with(b".tdb") {
            continue;
        }
        let name = String::from_utf8_lossy(name).into_owned();
        let stem = &name[..name.len() - 4];
        let meta_path = format!("{folder}/{stem}.meta");
        match session::read_cache_meta(&meta_path) {
            Err(e) => {
                zprint!("WARNING: {meta_path} could not be read ({e}): skipping\n");
                warnings += 1;
            }
            Ok(None) => {
                zprint!("WARNING: {meta_path} has no path= entry: skipping\n");
                warnings += 1;
            }
            Ok(Some(meta)) => entries.push(Entry {
                cache_path: format!("{folder}/{name}"),
                meta,
            }),
        }
    }
    if entries.is_empty() {
        zprint!("No cache files found in {folder}\n");
        return Ok(());
    }
    entries.sort_by(|a, b| a.cache_path.as_bytes().cmp(b.cache_path.as_bytes()));

    let skip = config.skip_duplicates && !args.force;
    let stored = if skip {
        let identifiers: Vec<&str> = entries.iter().map(|e| e.meta.identifier.as_str()).collect();
        session::stored_flags(config, &identifiers)?
    } else {
        vec![false; entries.len()]
    };
    let to_store: Vec<CachedFile<'_>> = entries
        .iter()
        .zip(&stored)
        .filter(|(_, s)| !**s)
        .map(|(e, _)| CachedFile {
            cache_path: &e.cache_path,
            meta: &e.meta,
        })
        .collect();
    let results = if to_store.is_empty() {
        Vec::new()
    } else {
        session::prepare_db(config, true)?;
        session::store_cached_files(&to_store, config)?
    };

    let total = entries.len();
    let mut next = 0;
    let mut failed = 0;
    for (index, (e, &is_stored)) in entries.iter().zip(&stored).enumerate() {
        let index = index + 1;
        if is_stored {
            zprint!(
                "{index}/{total}, {}, SKIPPED: already indexed audio file\n",
                e.meta.identifier
            );
            continue;
        }
        let result = results[next];
        next += 1;
        match result {
            Some(err) => {
                failed += 1;
                zprint!(
                    "{index}/{total}, {}, FAILED: {} ({})\n",
                    e.meta.identifier,
                    err.name(),
                    e.cache_path
                );
            }
            None => zprint!(
                "{index}/{total}, {}, stored from cache\n",
                e.meta.identifier
            ),
        }
    }
    zprint!(
        "Stored {} cache file(s), skipped {} already indexed, {failed} failed, {warnings} warning(s)\n",
        to_store.len() - failed,
        total - to_store.len()
    );
    if failed > 0 {
        return Err(Error::ProcessingFailed);
    }
    Ok(())
}
