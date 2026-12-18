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

//! Raw mono 32-bit float PCM reader (`olaf_reader_stream.c`).

use std::fs::File;
use std::io::{self, BufReader, Read};

/// Reads little-endian `f32` samples from a file or standard input, one hop
/// at a time.
pub struct Reader {
    source: Box<dyn Read>,
    hop: usize,
    bytes: Vec<u8>,
    total_samples_read: usize,
    failed: bool,
    end_of_file_reached: bool,
}

impl Reader {
    /// Opens `source`, or standard input for `None`. On failure prints the C
    /// message and returns the OS error.
    pub fn new(hop: usize, source: Option<&str>) -> io::Result<Reader> {
        let input: Box<dyn Read> = match source {
            None => Box::new(BufReader::with_capacity(1 << 16, io::stdin())),
            Some(path) => match File::open(path) {
                Ok(f) => Box::new(BufReader::with_capacity(1 << 16, f)),
                Err(e) => {
                    crate::ceprintln!("Audio file {path} not found or unreadable.");
                    return Err(e);
                }
            },
        };
        Ok(Reader {
            source: input,
            hop,
            bytes: vec![0; hop * 4],
            total_samples_read: 0,
            failed: false,
            end_of_file_reached: false,
        })
    }

    /// Reads up to one hop of fresh samples into `samples` and returns how many
    /// complete samples were read, like `fread` with a 4-byte item size.
    pub fn read_samples(&mut self, samples: &mut [f32]) -> usize {
        let want = self.hop * 4;
        let mut got = 0;
        while got < want {
            match self.source.read(&mut self.bytes[got..want]) {
                Ok(0) => {
                    self.end_of_file_reached = true;
                    break;
                }
                Ok(n) => got += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    crate::ceprintln!("Error while reading audio file");
                    self.end_of_file_reached = true;
                    self.failed = true;
                    break;
                }
            }
        }
        let n = got / 4;
        for (i, chunk) in self.bytes[..n * 4].chunks_exact(4).enumerate() {
            samples[i] = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        self.total_samples_read += n;
        n
    }

    /// Whether a read failed.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Samples read so far.
    pub fn total_samples_read(&self) -> usize {
        self.total_samples_read
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if !self.end_of_file_reached {
            crate::ceprintln!("Warning: not reached end of file");
        }
    }
}
