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

//! `olaf stats`: a summary of the indexed collection, optionally with every
//! recording and LMDB details.

use std::fmt::Write as _;

use olaf::db::Storage;
use olaf::meta::Metadata;

use super::Args;
use crate::error::{Error, Result};
use crate::output::{self, Format};
use crate::session::ReadDb;
use crate::zfmt::{fixed, shortest};

pub fn execute(args: &mut Args<'_>) -> Result<()> {
    let config = args.config;
    let verbose = config.verbose || args.verbose;
    let mut report = Report {
        w: Vec::new(),
        format: args.format.unwrap_or(Format::Human),
        files: args.files || verbose,
        db: args.db || verbose,
        limit: args.limit.unwrap_or(u64::MAX),
        count: 0,
        seconds: 0.0,
        prints: 0,
    };
    let mut db = ReadDb::open(config)?;
    report.begin();
    let storage = match db.as_mut() {
        Some(handle) => handle.report(|id, meta| report.record(id, meta)),
        None => Ok(Storage::default()),
    };
    if let Some(handle) = db {
        handle.close();
    }
    // Like upstream's buffered writer, a failed scan prints nothing.
    let storage = storage?;
    report.finish(&config.db_folder, &storage);
    output::emit_stdout(&report.w);
    Ok(())
}

/// 1,234,567
pub fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn size(w: &mut String, bytes: f64) {
    let units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let mut value = bytes;
    let mut i = 0;
    while value >= 1024.0 && i + 1 < units.len() {
        value /= 1024.0;
        i += 1;
    }
    let _ = writeln!(w, "{} {}", fixed(value, 2), units[i]);
}

fn duration(w: &mut String, seconds: f64) {
    if seconds >= 1e18 {
        let _ = write!(w, "{}s", fixed(seconds, 1));
        return;
    }
    let ticks = (seconds * 10.0).round() as u64;
    let _ = write!(
        w,
        "{}:{:02}:{:02}.{}",
        ticks / 36000,
        ticks / 600 % 60,
        ticks / 10 % 60,
        ticks % 10
    );
}

fn rate(prints: u64, seconds: f64) -> f64 {
    if seconds > 0.0 {
        prints as f64 / seconds
    } else {
        0.0
    }
}

/// Rows precede the summary, so every format needs one pass.
struct Report {
    w: Vec<u8>,
    format: Format,
    files: bool,
    db: bool,
    limit: u64,
    count: u64,
    seconds: f64,
    prints: u64,
}

impl Report {
    fn begin(&mut self) {
        match self.format {
            Format::Human => {}
            Format::Json => {
                self.w
                    .extend_from_slice(if self.files { b"{\"files\":[" } else { b"{" })
            }
            Format::Csv => {
                self.w.extend_from_slice(b"type,id,path,duration_seconds,fingerprints,fingerprints_per_second,recordings,database_bytes,bytes_per_hour");
                if self.db {
                    self.w
                        .extend_from_slice(b",page_size_bytes,tree_depth,index_entries");
                }
                self.w.push(b'\n');
            }
        }
    }

    fn record(&mut self, id: u32, meta: &Metadata) -> Result<()> {
        if meta.fingerprints < 0 || !meta.duration.is_finite() || meta.duration < 0.0 {
            return Err(Error::InvalidMetadata);
        }
        let prints = meta.fingerprints as u64;
        let seconds = f64::from(meta.duration);
        self.count += 1;
        self.prints = self.prints.checked_add(prints).ok_or(Error::Overflow)?;
        self.seconds += seconds;
        if !self.files || self.count > self.limit {
            return Ok(());
        }
        let r = rate(prints, seconds);
        let mut s = String::new();
        match self.format {
            Format::Human => {
                if self.count == 1 {
                    s.push_str("        ID  Duration    Fingerprints    FP/s  Path\n");
                }
                let _ = write!(s, "{id:>10}  ");
                duration(&mut s, seconds);
                let _ = write!(s, "  {:>12}  {:>6}  ", grouped(prints), fixed(r, 2));
                self.w.extend_from_slice(s.as_bytes());
                self.w.extend_from_slice(&meta.path);
                self.w.push(b'\n');
            }
            Format::Json => {
                if self.count > 1 {
                    self.w.push(b',');
                }
                let _ = write!(s, "{{\"id\":{id},\"path\":");
                self.w.extend_from_slice(s.as_bytes());
                output::json_string(&mut self.w, &meta.path);
                let tail = format!(",\"duration_seconds\":{},\"fingerprints\":{prints},\"fingerprints_per_second\":{}}}", shortest(seconds), shortest(r));
                self.w.extend_from_slice(tail.as_bytes());
            }
            Format::Csv => {
                self.w.extend_from_slice(format!("file,{id},").as_bytes());
                output::csv_field(&mut self.w, &meta.path);
                let tail = format!(",{},{prints},{},,,", shortest(seconds), shortest(r));
                self.w.extend_from_slice(tail.as_bytes());
                if self.db {
                    self.w.extend_from_slice(b",,,");
                }
                self.w.push(b'\n');
            }
        }
        Ok(())
    }

    fn finish(&mut self, path: &str, storage: &Storage) {
        let r = rate(self.prints, self.seconds);
        let file_bytes = storage.file_bytes as f64;
        let per_hour = if self.seconds > 0.0 {
            file_bytes * 3600.0 / self.seconds
        } else {
            0.0
        };
        let mut s = String::new();
        match self.format {
            Format::Human => {
                if self.files && self.count != 0 {
                    s.push('\n');
                }
                let _ = writeln!(s, "Olaf database\n  Location             {path}");
                let _ = writeln!(s, "  Recordings           {}", grouped(self.count));
                s.push_str("  Audio duration       ");
                if self.seconds >= 3600.0 && self.seconds < 1e18 {
                    let hours = (self.seconds / 3600.0) as u64;
                    let minutes = (self.seconds / 60.0) as u64;
                    let _ = write!(s, "{} h {} min", grouped(hours), minutes % 60);
                } else {
                    duration(&mut s, self.seconds);
                }
                let _ = writeln!(s, "\n  Fingerprints         {}", grouped(self.prints));
                let _ = writeln!(s, "  Fingerprints/second  {}", fixed(r, 2));
                s.push_str("  Database size        ");
                size(&mut s, file_bytes);
                s.push_str("  Storage per hour     ");
                size(&mut s, per_hour);
                if self.db {
                    let _ = writeln!(
                        s,
                        "\nLMDB\n  Page size            {} bytes",
                        grouped(u64::from(storage.page_size))
                    );
                    let _ = writeln!(s, "  B-tree depth         {}", storage.depth);
                    let _ = writeln!(s, "  Index entries        {}", grouped(storage.entries));
                }
                self.w.extend_from_slice(s.as_bytes());
            }
            Format::Json => {
                if self.files {
                    self.w.extend_from_slice(b"],");
                }
                self.w.extend_from_slice(b"\"location\":");
                output::json_string(&mut self.w, path.as_bytes());
                let _ = write!(
                    s,
                    ",\"recordings\":{},\"duration_seconds\":{},\"fingerprints\":{},\"fingerprints_per_second\":{},\"database_bytes\":{},\"bytes_per_hour\":{}",
                    self.count,
                    shortest(self.seconds),
                    self.prints,
                    shortest(r),
                    storage.file_bytes,
                    shortest(per_hour)
                );
                if self.db {
                    let _ = write!(
                        s,
                        ",\"db\":{{\"page_size_bytes\":{},\"tree_depth\":{},\"index_entries\":{}}}",
                        storage.page_size, storage.depth, storage.entries
                    );
                }
                s.push_str("}\n");
                self.w.extend_from_slice(s.as_bytes());
            }
            Format::Csv => {
                self.w.extend_from_slice(b"summary,,");
                output::csv_field(&mut self.w, path.as_bytes());
                let _ = write!(
                    s,
                    ",{},{},{},{},{},{}",
                    shortest(self.seconds),
                    self.prints,
                    shortest(r),
                    self.count,
                    storage.file_bytes,
                    shortest(per_hour)
                );
                if self.db {
                    let _ = write!(
                        s,
                        ",{},{},{}",
                        storage.page_size, storage.depth, storage.entries
                    );
                }
                s.push('\n');
                self.w.extend_from_slice(s.as_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouping_and_durations() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
        let mut s = String::new();
        duration(&mut s, 3725.46);
        assert_eq!(s, "1:02:05.5");
        let mut s = String::new();
        size(&mut s, 1536.0);
        assert_eq!(s, "1.50 KiB\n");
    }
}
